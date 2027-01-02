//! Simpler copies of meshes, for things too far away to show their detail.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;

struct Parts {
    pos: Vec<Vec3>,
    nrm: Vec<Vec3>,
    uv: Vec<Vec2>,
    idx: Vec<usize>,
}

fn read(mesh: &Mesh) -> Option<Parts> {
    let Ok(Some(VertexAttributeValues::Float32x3(pos))) = mesh.try_attribute_option(Mesh::ATTRIBUTE_POSITION) else { return None };
    let Ok(Some(VertexAttributeValues::Float32x3(nrm))) = mesh.try_attribute_option(Mesh::ATTRIBUTE_NORMAL) else { return None };
    let Ok(Some(VertexAttributeValues::Float32x2(uv))) = mesh.try_attribute_option(Mesh::ATTRIBUTE_UV_0) else { return None };
    let idx = mesh.try_indices_option().ok()??.iter().collect();
    Some(Parts {
        pos: pos.iter().map(|p| Vec3::from(*p)).collect(),
        nrm: nrm.iter().map(|p| Vec3::from(*p)).collect(),
        uv: uv.iter().map(|p| Vec2::from(*p)).collect(),
        idx,
    })
}

fn write(p: Parts) -> Mesh {
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, p.pos.iter().map(|v| v.to_array()).collect::<Vec<_>>())
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, p.nrm.iter().map(|v| v.to_array()).collect::<Vec<_>>())
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, p.uv.iter().map(|v| v.to_array()).collect::<Vec<_>>())
        .with_inserted_indices(Indices::U32(p.idx.iter().map(|i| *i as u32).collect()))
}

/// Keeps about `share` of the separate pieces of a mesh, such as the leaf cards of a tree, and
/// enlarges them so that the crown stays as dense as before.
pub fn thin_out(mesh: &Mesh, share: f32) -> Option<Mesh> {
    let p = read(mesh)?;
    // Corners joined by a triangle belong to the same piece.
    let mut parent: Vec<usize> = (0..p.pos.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for t in p.idx.chunks_exact(3) {
        for k in [1, 2] {
            let (a, b) = (root(&mut parent, t[0]), root(&mut parent, t[k]));
            parent[a.max(b)] = a.min(b);
        }
    }
    let mut pieces: Vec<Vec<usize>> = Vec::new();
    let mut number: HashMap<usize, usize> = HashMap::new();
    for i in 0..p.pos.len() {
        let r = root(&mut parent, i);
        let n = *number.entry(r).or_insert_with(|| {
            pieces.push(Vec::new());
            pieces.len() - 1
        });
        pieces[n].push(i);
    }
    // Neighbours in the file are neighbours in the tree; this picks them evenly.
    let kept = |n: usize| (n as f32 * 0.618_034).fract() < share;
    // Larger cards also cover each other more, so they need not make up for all the area.
    let grow = (1.0 / share).sqrt() * 0.95;
    let mut place = vec![usize::MAX; p.pos.len()];
    let mut out = Parts { pos: vec![], nrm: vec![], uv: vec![], idx: vec![] };
    for piece in pieces.iter().enumerate().filter(|(n, _)| kept(*n)).map(|(_, v)| v) {
        let centre = piece.iter().map(|i| p.pos[*i]).sum::<Vec3>() / piece.len() as f32;
        for &i in piece {
            place[i] = out.pos.len();
            out.pos.push(centre + (p.pos[i] - centre) * grow);
            out.nrm.push(p.nrm[i]);
            out.uv.push(p.uv[i]);
        }
    }
    for t in p.idx.chunks_exact(3).filter(|t| place[t[0]] != usize::MAX) {
        out.idx.extend(t.iter().map(|i| place[*i]));
    }
    (!out.idx.is_empty()).then(|| write(out))
}

/// Merges all corners within each cell of a grid, `cells` along the longest side.
pub fn cluster(mesh: &Mesh, cells: u32) -> Option<Mesh> {
    let p = read(mesh)?;
    let low = p.pos.iter().copied().reduce(Vec3::min)?;
    let high = p.pos.iter().copied().reduce(Vec3::max)?;
    let side = (high - low).max_element().max(1e-6) / cells as f32;
    // Shifted a little: a seam lying exactly between two cells would be torn by rounding.
    let low = low - side * 0.0137;
    let cell_of = |v: Vec3| ((v - low) / side).floor().as_ivec3();

    // One position per cell, or the surface would tear open along texture seams.
    let mut centres: HashMap<IVec3, (Vec3, f32)> = HashMap::new();
    for v in &p.pos {
        let c = centres.entry(cell_of(*v)).or_default();
        c.0 += *v;
        c.1 += 1.0;
    }
    // Corners from different places in the texture stay apart.
    let mut groups: HashMap<IVec3, Vec<usize>> = HashMap::new();
    let mut out = Parts { pos: vec![], nrm: vec![], uv: vec![], idx: vec![] };
    let mut place = Vec::with_capacity(p.pos.len());
    for i in 0..p.pos.len() {
        let cell = cell_of(p.pos[i]);
        let group = groups.entry(cell).or_default();
        let found = group.iter().copied().find(|g| out.uv[*g].distance(p.uv[i]) < 1.5 / cells as f32);
        let n = found.unwrap_or_else(|| {
            let (sum, count) = centres[&cell];
            out.pos.push(sum / count);
            out.nrm.push(Vec3::ZERO);
            out.uv.push(p.uv[i]);
            group.push(out.pos.len() - 1);
            out.pos.len() - 1
        });
        out.nrm[n] += p.nrm[i];
        place.push(n);
    }
    for n in &mut out.nrm {
        *n = n.normalize_or(Vec3::Y);
    }
    for t in p.idx.chunks_exact(3) {
        let [a, b, c] = [place[t[0]], place[t[1]], place[t[2]]];
        // Triangles that shrank to a line or a point are gone.
        if out.pos[a] != out.pos[b] && out.pos[b] != out.pos[c] && out.pos[a] != out.pos[c] {
            out.idx.extend([a, b, c]);
        }
    }
    (!out.idx.is_empty()).then(|| write(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn triangles(m: &Mesh) -> usize {
        m.indices().unwrap().len() / 3
    }

    fn size(m: &Mesh) -> Vec3 {
        let p = read(m).unwrap().pos;
        p.iter().copied().reduce(Vec3::max).unwrap() - p.iter().copied().reduce(Vec3::min).unwrap()
    }

    #[test]
    fn distant_boulders_keep_their_shape() {
        let ball = Sphere::new(1.0).mesh().uv(64, 32);
        let (near, far) = (cluster(&ball, 11).unwrap(), cluster(&ball, 6).unwrap());
        assert!(triangles(&near) < triangles(&ball) / 3, "{}", triangles(&near));
        assert!(triangles(&far) < triangles(&near) / 2, "{}", triangles(&far));
        assert!((size(&far) - size(&ball)).abs().max_element() < 0.4, "{}", size(&far));
        // Still closed: every edge between two places is shared by two triangles.
        let p = read(&far).unwrap();
        let spot = |i: usize| p.pos[i].to_array().map(f32::to_bits);
        let mut edges: HashMap<_, i32> = HashMap::new();
        for t in p.idx.chunks_exact(3) {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                *edges.entry((spot(a), spot(b))).or_default() += 1;
                *edges.entry((spot(b), spot(a))).or_default() -= 1;
            }
        }
        assert!(edges.values().all(|n| *n == 0));
    }

    #[test]
    fn distant_trees_have_fewer_but_larger_leaves() {
        let mut crown = Rectangle::new(1.0, 1.0).mesh().build();
        for i in 1..200 {
            let leaf = Rectangle::new(1.0, 1.0).mesh().build().translated_by(Vec3::new((i % 10) as f32, (i / 10) as f32, 0.0));
            crown.merge(&leaf).unwrap();
        }
        let far = thin_out(&crown, 0.16).unwrap();
        let kept = triangles(&far) as f32 / triangles(&crown) as f32;
        assert!((kept - 0.16).abs() < 0.03, "{kept}");
        assert!((size(&far) - size(&crown)).abs().max_element() < 2.5, "{}", size(&far));
    }
}
