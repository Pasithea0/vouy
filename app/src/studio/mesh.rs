//! Reads OBJ, STL, GLB and glTF models and draws them without a GPU.
//!
//! Everything here runs away from the UI thread. Only the picture goes back.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use base64::Engine as _;
use glam::{Mat3, Mat4, Quat, Vec3, vec3};
use serde_json::Value;

use super::file::read_limited;
use crate::i18n::tr;

pub const MAX_TRIANGLES: usize = 1_000_000;
const MAX_BYTES: u64 = 128 << 20;
const PLAIN: u32 = 0xc9ccd3;

#[derive(Default, Debug)]
pub struct Mesh {
    pub points: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
    /// One color per triangle, or empty when the whole model is plain.
    pub colors: Vec<u32>,
    pub min: Vec3,
    pub max: Vec3,
    /// Parts of the file that are not drawn.
    pub note: Option<String>,
}

fn too_many() -> String {
    crate::tf!("This model has more than {n} triangles", n = MAX_TRIANGLES)
}

pub fn load(path: &Path) -> Result<Mesh, String> {
    let (bytes, whole) = read_limited(path, MAX_BYTES)?;
    if !whole {
        return Err(tr("This file is too large to open here"));
    }
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut m = match ext.as_str() {
        "obj" => obj(&String::from_utf8_lossy(&bytes), &|name| read_beside(dir, name).ok().map(|b| String::from_utf8_lossy(&b).into_owned()))?,
        "stl" => stl(&bytes)?,
        "glb" => glb(&bytes, dir)?,
        _ => gltf(&serde_json::from_slice(&bytes).map_err(|e| e.to_string())?, None, dir)?,
    };
    m.finish()?;
    Ok(m)
}

/// Reads a file named inside a model, and only from the model's own folder.
fn read_beside(dir: &Path, name: &str) -> Result<Vec<u8>, String> {
    let name = unescape(name.trim());
    let rel = Path::new(&name);
    if name.contains("://") || !rel.components().all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir)) {
        return Err(crate::tf!("{file} is outside the model's folder", file = name));
    }
    let (bytes, whole) = read_limited(&dir.join(rel), MAX_BYTES).map_err(|_| crate::tf!("{file} is missing", file = name))?;
    if whole { Ok(bytes) } else { Err(tr("This file is too large to open here")) }
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Mesh {
    /// Checks every index, then fills in bounds and missing normals.
    fn finish(&mut self) -> Result<(), String> {
        let n = self.points.len() as u32;
        if self.triangles.len() > MAX_TRIANGLES {
            return Err(too_many());
        }
        let colored = self.colors.len() == self.triangles.len();
        let ok: Vec<bool> = self.triangles.iter().map(|t| t.iter().all(|i| *i < n && self.points[*i as usize].is_finite())).collect();
        if colored {
            let mut k = ok.iter();
            self.colors.retain(|_| *k.next().unwrap_or(&false));
        } else {
            self.colors.clear();
        }
        let mut k = ok.iter();
        self.triangles.retain(|_| *k.next().unwrap_or(&false));
        if self.triangles.is_empty() {
            return Err(tr("There is no surface to draw in this file"));
        }
        if self.colors.iter().all(|c| *c == PLAIN) {
            self.colors = vec![];
        }
        let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for t in &self.triangles {
            for i in t {
                lo = lo.min(self.points[*i as usize]);
                hi = hi.max(self.points[*i as usize]);
            }
        }
        (self.min, self.max) = (lo, hi);
        self.normals.resize(self.points.len(), Vec3::ZERO);
        let mut sums: HashMap<u32, Vec3> = HashMap::new();
        for t in &self.triangles {
            let [a, b, c] = t.map(|i| self.points[i as usize]);
            let face = (b - a).cross(c - a);
            for i in t {
                if self.normals[*i as usize].length_squared() < 0.25 {
                    *sums.entry(*i).or_insert(Vec3::ZERO) += face;
                }
            }
        }
        for (i, s) in sums {
            self.normals[i as usize] = s.normalize_or_zero();
        }
        Ok(())
    }

    pub fn size(&self) -> Vec3 {
        self.max - self.min
    }
}

fn obj(text: &str, open: &dyn Fn(&str) -> Option<String>) -> Result<Mesh, String> {
    let (mut points, mut normals): (Vec<Vec3>, Vec<Vec3>) = (vec![], vec![]);
    let mut paints: HashMap<String, u32> = HashMap::new();
    let mut color = PLAIN;
    let mut m = Mesh::default();
    let mut seen: HashMap<(u32, u32), u32> = HashMap::new();
    let three = |w: &mut dyn Iterator<Item = &str>| -> Option<Vec3> { Some(vec3(w.next()?.parse().ok()?, w.next()?.parse().ok()?, w.next()?.parse().ok()?)) };
    let mut face: Vec<u32> = vec![];
    for (n, line) in text.lines().enumerate() {
        let mut w = line.split_whitespace();
        let bad = || crate::tf!("Line {line} can't be read", line = n + 1);
        match w.next() {
            Some("v") => points.push(three(&mut w).ok_or_else(bad)?),
            Some("vn") => normals.push(three(&mut w).ok_or_else(bad)?.normalize_or_zero()),
            Some("mtllib") => {
                let name = line.trim_start().trim_start_matches("mtllib").trim();
                let mut now = String::new();
                for l in open(name).unwrap_or_default().lines() {
                    let mut w = l.split_whitespace();
                    match w.next() {
                        Some("newmtl") => now = w.collect::<Vec<_>>().join(" "),
                        Some("Kd") => {
                            if let Some(c) = three(&mut w) {
                                paints.insert(now.clone(), pack(c));
                            }
                        }
                        _ => {}
                    }
                }
            }
            Some("usemtl") => color = paints.get(&w.collect::<Vec<_>>().join(" ")).copied().unwrap_or(PLAIN),
            Some("f") => {
                face.clear();
                for corner in w {
                    let mut parts = corner.split('/');
                    let at = |s: Option<&str>, len: usize| -> Option<u32> {
                        let i: i64 = s?.parse().ok()?;
                        let i = if i < 0 { len as i64 + i } else { i - 1 };
                        (0..len as i64).contains(&i).then_some(i as u32)
                    };
                    let p = at(parts.next(), points.len()).ok_or_else(bad)?;
                    let nn = at(parts.nth(1), normals.len()).unwrap_or(u32::MAX);
                    let next = m.points.len() as u32;
                    face.push(*seen.entry((p, nn)).or_insert_with(|| {
                        m.points.push(points[p as usize]);
                        m.normals.push(normals.get(nn as usize).copied().unwrap_or(Vec3::ZERO));
                        next
                    }));
                }
                for i in 1..face.len().saturating_sub(1) {
                    m.triangles.push([face[0], face[i], face[i + 1]]);
                    m.colors.push(color);
                }
                if m.triangles.len() > MAX_TRIANGLES {
                    return Err(too_many());
                }
            }
            _ => {}
        }
    }
    Ok(m)
}

fn stl(b: &[u8]) -> Result<Mesh, String> {
    let mut m = Mesh::default();
    let count = b.get(80..84).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]) as usize);
    // Some binary files start with "solid" too, so trust the size first.
    let binary = count.is_some_and(|n| b.len() as u64 >= 84 + n as u64 * 50 && n > 0) && (!b.starts_with(b"solid") || count.is_some_and(|n| b.len() == 84 + n * 50));
    let mut corners: Vec<Vec3> = vec![];
    if binary {
        let n = count.unwrap_or(0);
        if n > MAX_TRIANGLES {
            return Err(too_many());
        }
        for t in b[84..].chunks_exact(50).take(n) {
            let f = |i: usize| f32::from_le_bytes([t[i], t[i + 1], t[i + 2], t[i + 3]]);
            corners.extend((0..3).map(|k| vec3(f(12 + k * 12), f(16 + k * 12), f(20 + k * 12))));
        }
    } else {
        let text = String::from_utf8_lossy(b);
        for l in text.lines() {
            if let Some(v) = l.trim_start().strip_prefix("vertex") {
                let n: Vec<f32> = v.split_whitespace().filter_map(|x| x.parse().ok()).collect();
                if n.len() != 3 {
                    return Err(tr("This STL file is damaged"));
                }
                corners.push(vec3(n[0], n[1], n[2]));
                if corners.len() > MAX_TRIANGLES * 3 {
                    return Err(too_many());
                }
            }
        }
    }
    // STL has no shared corners. Join the ones that agree on place and on
    // direction, so curves are smooth and edges stay sharp.
    let mut near: HashMap<[u32; 3], Vec<(u32, Vec3)>> = HashMap::with_capacity(corners.len() / 5);
    for t in corners.chunks_exact(3) {
        let face = (t[1] - t[0]).cross(t[2] - t[0]);
        let dir = face.normalize_or_zero();
        let mut out = [0; 3];
        for (o, p) in out.iter_mut().zip(t) {
            let list = near.entry(p.to_array().map(|x| (x + 0.).to_bits())).or_default();
            *o = match list.iter().find(|(_, d)| d.dot(dir) > 0.8) {
                Some((i, _)) => {
                    m.normals[*i as usize] += face;
                    *i
                }
                None => {
                    let i = m.points.len() as u32;
                    m.points.push(*p);
                    m.normals.push(face);
                    list.push((i, dir));
                    i
                }
            };
        }
        m.triangles.push(out);
    }
    m.normals.iter_mut().for_each(|n| *n = n.normalize_or_zero());
    Ok(m)
}

fn glb(b: &[u8], dir: &Path) -> Result<Mesh, String> {
    let word = |i: usize| b.get(i..i + 4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]) as usize);
    let broken = || tr("This GLB file is damaged");
    if !b.starts_with(b"glTF") || word(4) != Some(2) {
        return Err(broken());
    }
    let (mut at, mut doc, mut bin) = (12, None, None);
    while let (Some(len), Some(kind)) = (word(at), word(at + 4)) {
        let body = at.checked_add(8).and_then(|s| b.get(s..s.checked_add(len)?)).ok_or_else(broken)?;
        match kind {
            0x4E4F534A => doc = Some(serde_json::from_slice::<Value>(body).map_err(|e| e.to_string())?),
            0x004E4942 => bin = Some(body),
            _ => {}
        }
        at += 8 + len;
    }
    gltf(&doc.ok_or_else(broken)?, bin, dir)
}

struct Gltf<'a> {
    doc: &'a Value,
    buffers: Vec<std::borrow::Cow<'a, [u8]>>,
}

impl Gltf<'_> {
    fn n(v: &Value) -> usize {
        v.as_u64().unwrap_or(0) as usize
    }

    /// Reads an accessor as numbers, `width` per item.
    fn read(&self, index: &Value, width: usize) -> Result<Vec<f32>, String> {
        let broken = || tr("This model's data is damaged");
        let a = &self.doc["accessors"][index.as_u64().ok_or_else(broken)? as usize];
        let count = Self::n(&a["count"]);
        if count > MAX_TRIANGLES * 3 {
            return Err(too_many());
        }
        let Some(view) = a["bufferView"].as_u64() else {
            return if a.get("sparse").is_some() { Err(tr("This model uses sparse data, which can't be shown yet")) } else { Ok(vec![0.; count * width]) };
        };
        let v = &self.doc["bufferViews"][view as usize];
        let size = match Self::n(&a["componentType"]) {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return Err(broken()),
        };
        let stride = match Self::n(&v["byteStride"]) {
            0 => size * width,
            s => s,
        };
        let buf = self.buffers.get(Self::n(&v["buffer"])).ok_or_else(broken)?;
        let from = Self::n(&v["byteOffset"]).checked_add(Self::n(&a["byteOffset"])).ok_or_else(broken)?;
        let need = if count == 0 { 0 } else { (count - 1).checked_mul(stride).and_then(|n| n.checked_add(size * width)).ok_or_else(broken)? };
        let b = from.checked_add(need).and_then(|to| buf.get(from..to)).ok_or_else(broken)?;
        let kind = Self::n(&a["componentType"]);
        let unit = a["normalized"].as_bool().unwrap_or(false);
        let mut out = Vec::with_capacity(count * width);
        for i in 0..count {
            for k in 0..width {
                let c = &b[i * stride + k * size..];
                out.push(match kind {
                    5120 => c[0] as i8 as f32 / if unit { 127. } else { 1. },
                    5121 => c[0] as f32 / if unit { 255. } else { 1. },
                    5122 => i16::from_le_bytes([c[0], c[1]]) as f32 / if unit { 32767. } else { 1. },
                    5123 => u16::from_le_bytes([c[0], c[1]]) as f32 / if unit { 65535. } else { 1. },
                    // Indexes this large would lose digits, but the triangle limit keeps them small.
                    5125 => u32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f32,
                    _ => f32::from_le_bytes([c[0], c[1], c[2], c[3]]),
                });
            }
        }
        Ok(out)
    }
}

fn floats<const N: usize>(v: &Value) -> Option<[f32; N]> {
    let a: Vec<f32> = v.as_array()?.iter().filter_map(|x| x.as_f64().map(|f| f as f32)).collect();
    a.try_into().ok()
}

fn gltf(doc: &Value, bin: Option<&[u8]>, dir: &Path) -> Result<Mesh, String> {
    let needs: Vec<&str> = doc["extensionsRequired"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if let Some(x) = needs.iter().find(|x| x.contains("compression") || x.contains("meshopt")) {
        return Err(crate::tf!("This model is compressed with {name}, which can't be read here", name = x));
    }
    let mut buffers = vec![];
    for (i, b) in doc["buffers"].as_array().into_iter().flatten().enumerate() {
        buffers.push(match b["uri"].as_str() {
            Some(u) if u.starts_with("data:") => {
                let data = u.split_once(";base64,").map(|d| d.1).unwrap_or_default();
                base64::engine::general_purpose::STANDARD.decode(data).map_err(|e| e.to_string())?.into()
            }
            Some(u) => read_beside(dir, u)?.into(),
            None if i == 0 => bin.unwrap_or_default().into(),
            None => Vec::new().into(),
        });
    }
    let g = Gltf { doc, buffers };
    let mut m = Mesh::default();
    let nodes = doc["nodes"].as_array().map(Vec::as_slice).unwrap_or_default();
    let scene = &doc["scenes"][Gltf::n(&doc["scene"])];
    let mut todo: Vec<(usize, Mat4, usize)> = scene["nodes"].as_array().into_iter().flatten().map(|n| (Gltf::n(n), Mat4::IDENTITY, 0)).collect();
    if todo.is_empty() {
        todo = (0..nodes.len()).map(|n| (n, Mat4::IDENTITY, 0)).collect();
    }
    let (mut lines, mut textured, mut visits) = (false, false, 0);
    while let Some((n, parent, depth)) = todo.pop() {
        visits += 1;
        let Some(node) = nodes.get(n).filter(|_| depth < 64 && visits < 100_000) else { continue };
        let local = floats::<16>(&node["matrix"]).map(|a| Mat4::from_cols_array(&a)).unwrap_or_else(|| {
            let s = floats::<3>(&node["scale"]).map_or(Vec3::ONE, Vec3::from);
            let r = floats::<4>(&node["rotation"]).map_or(Quat::IDENTITY, |q| Quat::from_array(q).normalize());
            let t = floats::<3>(&node["translation"]).map_or(Vec3::ZERO, Vec3::from);
            Mat4::from_scale_rotation_translation(s, r, t)
        });
        let at = parent * local;
        todo.extend(node["children"].as_array().into_iter().flatten().map(|c| (Gltf::n(c), at, depth + 1)));
        let Some(mesh) = node["mesh"].as_u64() else { continue };
        for prim in doc["meshes"][mesh as usize]["primitives"].as_array().into_iter().flatten() {
            let mode = prim["mode"].as_u64().unwrap_or(4);
            if !(4..=6).contains(&mode) {
                lines = true;
                continue;
            }
            let base = m.points.len() as u32;
            let pos = g.read(&prim["attributes"]["POSITION"], 3)?;
            m.points.extend(pos.chunks_exact(3).map(|p| at.transform_point3(vec3(p[0], p[1], p[2]))));
            let turn = Mat3::from_mat4(at).inverse().transpose();
            if let Some(ix) = prim["attributes"].get("NORMAL") {
                m.normals.extend(g.read(ix, 3)?.chunks_exact(3).map(|p| (turn * vec3(p[0], p[1], p[2])).normalize_or_zero()));
            }
            m.normals.resize(m.points.len(), Vec3::ZERO);
            let ix: Vec<u32> = match prim.get("indices") {
                Some(i) => g.read(i, 1)?.into_iter().map(|i| base.saturating_add(i as u32)).collect(),
                None => (base..m.points.len() as u32).collect(),
            };
            let mat = prim["material"].as_u64().map(|i| &doc["materials"][i as usize]["pbrMetallicRoughness"]);
            textured |= mat.is_some_and(|m| m.get("baseColorTexture").is_some());
            let color = mat.map_or(PLAIN, |m| floats::<4>(&m["baseColorFactor"]).map_or(0xe6e6e6, |c| pack(vec3(c[0], c[1], c[2]).powf(1. / 2.2))));
            let from = m.triangles.len();
            match mode {
                4 => m.triangles.extend(ix.chunks_exact(3).map(|t| [t[0], t[1], t[2]])),
                5 => m.triangles.extend(ix.windows(3).enumerate().map(|(i, t)| if i % 2 == 0 { [t[0], t[1], t[2]] } else { [t[1], t[0], t[2]] })),
                _ => m.triangles.extend(ix.windows(2).skip(1).map(|t| [ix[0], t[0], t[1]])),
            }
            m.colors.resize(m.colors.len() + m.triangles.len() - from, color);
            if m.triangles.len() > MAX_TRIANGLES || m.points.len() > MAX_TRIANGLES * 3 {
                return Err(too_many());
            }
        }
    }
    if textured {
        m.note = Some(tr("Shown without its textures"));
    } else if lines {
        m.note = Some(tr("Lines and points are not shown"));
    }
    Ok(m)
}

fn pack(c: Vec3) -> u32 {
    let c = (c.clamp(Vec3::ZERO, Vec3::ONE) * 255.).round();
    (c.x as u32) << 16 | (c.y as u32) << 8 | c.z as u32
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Camera {
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
    /// Shift of the picture, in model radii.
    pub pan: (f32, f32),
    /// Most CAD files point Z up.
    pub z_up: bool,
}

impl Camera {
    pub fn new(z_up: bool) -> Self {
        Self { yaw: 0.6, pitch: 0.42, zoom: 1., pan: (0., 0.), z_up }
    }

    pub fn turn(&self) -> Mat3 {
        let up = if self.z_up { Mat3::from_rotation_x(-std::f32::consts::FRAC_PI_2) } else { Mat3::IDENTITY };
        Mat3::from_rotation_x(self.pitch) * Mat3::from_rotation_y(-self.yaw) * up
    }
}

/// Draws the model as BGRA with a clear background. Gives up early, with
/// nothing, when `stop` is set because a newer picture is wanted.
pub fn draw(m: &Mesh, cam: Camera, w: usize, h: usize, stop: &AtomicBool) -> Option<Vec<u8>> {
    if w == 0 || h == 0 {
        return None;
    }
    let turn = cam.turn();
    let mid = (m.min + m.max) / 2.;
    let radius = (m.size().length() / 2.).max(1e-12);
    // A gentle perspective: the eye sits three radii away.
    let eye = 3.;
    let scale = w.min(h) as f32 * 0.47 * cam.zoom * (eye * eye - 1f32).sqrt();
    let (cx, cy) = (w as f32 / 2. + cam.pan.0 * scale / eye, h as f32 / 2. + cam.pan.1 * scale / eye);
    let seen: Vec<(Vec3, Vec3)> = m
        .points
        .iter()
        .zip(&m.normals)
        .map(|(p, n)| {
            let q = turn * ((*p - mid) / radius);
            let inv = 1. / (eye - q.z).max(0.05);
            (vec3(cx + q.x * scale * inv, cy - q.y * scale * inv, inv), turn * *n)
        })
        .collect();
    if stop.load(Ordering::Relaxed) {
        return None;
    }
    let bands = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 4).min(h);
    let tall = h.div_ceil(bands);
    let mut out = vec![0u8; w * h * 4];
    std::thread::scope(|s| {
        for (i, part) in out.chunks_mut(tall * w * 4).enumerate() {
            let seen = &seen;
            s.spawn(move || band(m, seen, part, w, i * tall, stop));
        }
    });
    (!stop.load(Ordering::Relaxed)).then_some(out)
}

fn band(m: &Mesh, seen: &[(Vec3, Vec3)], out: &mut [u8], w: usize, top: usize, stop: &AtomicBool) {
    let rows = out.len() / 4 / w;
    let (y0, y1) = (top as f32, (top + rows) as f32);
    let mut depth = vec![0f32; w * rows];
    let key = vec3(-0.45, 0.65, 0.61).normalize();
    let half = (key + Vec3::Z).normalize();
    for (n, t) in m.triangles.iter().enumerate() {
        if n & 0x3fff == 0 && stop.load(Ordering::Relaxed) {
            return;
        }
        let [(a, na), (b, nb), (c, nc)] = t.map(|i| seen[i as usize]);
        let (lo, hi) = (a.y.min(b.y).min(c.y).max(y0), a.y.max(b.y).max(c.y).min(y1));
        let (le, ri) = (a.x.min(b.x).min(c.x).max(0.), a.x.max(b.x).max(c.x).min(w as f32));
        if lo >= hi || le >= ri {
            continue;
        }
        let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
        if area.abs() < 1e-9 {
            continue;
        }
        let inv = 1. / area;
        let color = m.colors.get(n).copied().unwrap_or(PLAIN);
        let base = vec3((color >> 16 & 255) as f32, (color >> 8 & 255) as f32, (color & 255) as f32);
        for y in lo.floor() as usize..(hi.ceil() as usize).min(top + rows) {
            let py = y as f32 + 0.5;
            for x in le.floor() as usize..(ri.ceil() as usize).min(w) {
                let px = x as f32 + 0.5;
                let u = ((c.x - b.x) * (py - b.y) - (c.y - b.y) * (px - b.x)) * inv;
                let v = ((a.x - c.x) * (py - c.y) - (a.y - c.y) * (px - c.x)) * inv;
                let k = 1. - u - v;
                if u < 0. || v < 0. || k < 0. {
                    continue;
                }
                let z = u * a.z + v * b.z + k * c.z;
                let at = (y - top) * w + x;
                if z <= depth[at] {
                    continue;
                }
                depth[at] = z;
                let mut nn = (na * u + nb * v + nc * k).normalize_or_zero();
                if nn.z < 0. {
                    // Light both sides: many models are open or turned inside out.
                    nn = -nn;
                }
                let light = 0.34 + 0.62 * (nn.dot(key) * 0.5 + 0.5).powi(2) + 0.12 * nn.y.max(0.);
                let rim = (1. - nn.z).powi(3) * 0.12;
                let shine = nn.dot(half).max(0.).powi(40) * 34.;
                let c = base * (light + rim) + Vec3::splat(shine);
                let q = &mut out[at * 4..at * 4 + 4];
                q[0] = c.z.min(255.) as u8;
                q[1] = c.y.min(255.) as u8;
                q[2] = c.x.min(255.) as u8;
                q[3] = 255;
            }
        }
    }
}

/// Halves a picture drawn at twice the size, which smooths its edges.
pub fn halve(big: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 4];
            for (dy, dx) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                let q = &big[((y * 2 + dy) * w * 2 + x * 2 + dx) * 4..][..4];
                let a = u32::from(q[3] > 0);
                (0..3).for_each(|k| sum[k] += q[k] as u32 * a);
                sum[3] += a;
            }
            let q = &mut out[(y * w + x) * 4..][..4];
            if sum[3] > 0 {
                // Straight alpha: the color is that of the covered part.
                (0..3).for_each(|k| q[k] = (sum[k] / sum[3]) as u8);
                q[3] = (sum[3] * 255 / 4) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUBE: &str = "mtllib c.mtl\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 0 1\nv 1 0 1\nv 1 1 1\nv 0 1 1\nusemtl red one\nf 1 4 3 2\nf 5 6 7 8\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf -4 -8 -5 -1\n";

    fn cube() -> Mesh {
        let mut m = obj(CUBE, &|_| Some("newmtl red one\nKd 1 0 0\n".into())).unwrap();
        m.finish().unwrap();
        m
    }

    fn drawn(m: &Mesh, cam: Camera) -> Vec<u8> {
        draw(m, cam, 64, 64, &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn obj_reads_faces_colors_and_negative_indexes() {
        let m = cube();
        assert_eq!((m.triangles.len(), m.size()), (12, Vec3::ONE));
        assert!(m.colors.iter().all(|c| *c == 0xff0000));
        assert!(obj("v 0 0 0\nf 1 2 9\n", &|_| None).is_err());
        assert!(obj("v 0 zero 0\n", &|_| None).unwrap_err().contains('1'));
        let mut none = obj("v 0 0 0\n", &|_| None).unwrap();
        assert!(none.finish().is_err());
    }

    #[test]
    fn stl_reads_both_kinds_and_keeps_edges_sharp() {
        let c = cube();
        let (mut bin, mut text) = (vec![0u8; 80], String::from("solid x\n"));
        bin[..5].copy_from_slice(b"solid");
        bin.extend((c.triangles.len() as u32).to_le_bytes());
        for t in &c.triangles {
            bin.extend([0u8; 12]);
            text.push_str("facet normal 0 0 0\nouter loop\n");
            for i in t {
                let p = c.points[*i as usize];
                p.to_array().iter().for_each(|v| bin.extend(v.to_le_bytes()));
                text.push_str(&format!("  vertex {} {} {}\n", p.x, p.y, p.z));
            }
            bin.extend([0u8; 2]);
            text.push_str("endloop\nendfacet\n");
        }
        for mut m in [stl(&bin).unwrap(), stl(text.as_bytes()).unwrap()] {
            m.finish().unwrap();
            assert_eq!((m.triangles.len(), m.points.len(), m.size()), (12, 24, Vec3::ONE));
        }
        let mut cut = bin.clone();
        cut.truncate(200);
        assert!(stl(&cut).and_then(|mut m| m.finish()).is_err());
    }

    fn triangle(extra: &str) -> (String, Vec<u8>) {
        let mut bin = vec![];
        for v in [0f32, 0., 0., 1., 0., 0., 0., 1., 0.] {
            bin.extend(v.to_le_bytes());
        }
        let doc = format!(
            r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"children":[1],"translation":[5,0,0]}},{{"mesh":0,"scale":[2,2,2]}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],"bufferViews":[{{"buffer":0,"byteLength":36}}],"buffers":[{{"byteLength":36{extra}}}]}}"#
        );
        (doc, bin)
    }

    #[test]
    fn glb_and_gltf_apply_every_parent_and_check_every_range() {
        let (doc, bin) = triangle("");
        let mut body = doc.into_bytes();
        while body.len() % 4 != 0 {
            body.push(b' ');
        }
        let mut b = b"glTF".to_vec();
        b.extend(2u32.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        for (kind, data) in [(0x4E4F534Au32, &body), (0x004E4942, &bin)] {
            b.extend((data.len() as u32).to_le_bytes());
            b.extend(kind.to_le_bytes());
            b.extend(data);
        }
        let mut m = glb(&b, Path::new(".")).unwrap();
        m.finish().unwrap();
        assert_eq!((m.min, m.max), (vec3(5., 0., 0.), vec3(7., 2., 0.)));
        assert!(glb(&b[..b.len() - 8], Path::new(".")).is_err());

        let data = base64::engine::general_purpose::STANDARD.encode(&bin);
        let (doc, _) = triangle(&format!(r#","uri":"data:application/octet-stream;base64,{data}""#));
        assert_eq!(gltf(&serde_json::from_str(&doc).unwrap(), None, Path::new(".")).unwrap().triangles.len(), 1);
        let (doc, _) = triangle(r#","uri":"../../secret.bin""#);
        assert!(gltf(&serde_json::from_str(&doc).unwrap(), None, Path::new(".")).unwrap_err().contains("secret"));
    }

    #[test]
    fn the_picture_shows_the_near_side_and_follows_the_camera() {
        let m = cube();
        let front = drawn(&m, Camera { yaw: 0., pitch: 0., ..Camera::new(false) });
        let at = |b: &[u8], x: usize, y: usize| [b[(y * 64 + x) * 4 + 2], b[(y * 64 + x) * 4 + 1], b[(y * 64 + x) * 4 + 3]];
        assert_eq!(at(&front, 1, 1)[2], 0, "clear around the model");
        assert!(at(&front, 32, 32)[0] > 120 && at(&front, 32, 32)[1] < 60);
        assert_ne!(front, drawn(&m, Camera::new(false)));
        let far = drawn(&m, Camera { zoom: 0.3, ..Camera::new(false) });
        let ink = |b: &[u8]| b.chunks(4).filter(|p| p[3] > 0).count();
        assert!(ink(&far) * 4 < ink(&front));
        assert!(draw(&m, Camera::new(false), 64, 64, &AtomicBool::new(true)).is_none());
        let small = halve(&front, 32, 32);
        assert_eq!(small.len(), 32 * 32 * 4);
        assert_eq!(small[(16 * 32 + 16) * 4 + 3], 255);
    }
}
