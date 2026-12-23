use glam::{Mat3, Vec3, vec3 as v};
use std::f32::consts::TAU;
type R = Mat3;
const X: fn(f32) -> R = R::from_rotation_x;
const Y: fn(f32) -> R = R::from_rotation_y;
const Z: fn(f32) -> R = R::from_rotation_z;

const INK: u32 = 0x152854;
const WHITE: u32 = 0xfffaff;
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mood {
    Watch,
    Wave,
    Think,
    Fly,
    Sneeze,
    Nap,
    Type,
    Pout,
    Cheer,
    Stretch,
}
struct Studio {
    n: usize,
    depth: Vec<f32>,
    rgb: Vec<u8>,
    root: R,
    offset: Vec3,
}
impl Studio {
    fn oval(&mut self, at: Vec3, r: Vec3, rot: R, col: u32) {
        let n = self.n;
        let scale = n as f32 / 3.51;
        let p = (self.root * at + self.offset) * scale + v(n as f32 * 0.5, n as f32 * 0.5, 0.);
        let m = self.root * rot * R::from_diagonal(r * scale);
        let bound = |d: Vec3| (m.transpose() * d).length() + 1.;
        let (w, h) = (bound(Vec3::X), bound(Vec3::Y));
        let inv = m.inverse();
        let dz = inv.z_axis;
        let aa = dz.length_squared().recip();
        let base = v(
            (col >> 16) as f32,
            ((col >> 8) & 255) as f32,
            (col & 255) as f32,
        );
        let key = v(-0.46, 0.74, 0.49);
        let glint = v(-0.26, 0.42, 0.87);
        for y in (p.y - h) as usize..((p.y + h) as usize).min(n) {
            let start = inv.y_axis * (y as f32 + 0.5 - p.y);
            for x in (p.x - w) as usize..((p.x + w) as usize).min(n) {
                let a = start + inv.x_axis * (x as f32 + 0.5 - p.x);
                let b = dz.dot(a) * aa;
                let det = b * b + (1. - a.length_squared()) * aa;
                if det < 0. {
                    continue;
                }
                let z = det.sqrt() - b;
                let j = (n - 1 - y) * n + x;
                if z + p.z <= self.depth[j] {
                    continue;
                }
                self.depth[j] = z + p.z;
                let normal = (inv.transpose() * (a + dz * z)).normalize();
                let diffuse = 0.79 + 0.28 * normal.dot(key) + 0.07 * normal.z;
                let rim = (1. - normal.z).max(0.).powi(3);
                let shine = normal.dot(glint).max(0.).powi(14);
                let c = base * diffuse
                    + v(25., 36., 44.) * rim
                    + v(24., 22., 20.) * shine
                    + v(12., 7., 10.) * (-normal.y).max(0.);
                self.rgb[4 * j..4 * j + 4].copy_from_slice(&[c.x as u8, c.y as u8, c.z as u8, 255]);
            }
        }
    }
}
pub fn render(
    size: usize,
    time: f32,
    angle: f32,
    gaze: (f32, f32),
    m: Mood,
    style: usize,
    mix: f32,
    dark: bool,
    glasses: bool,
) -> Vec<u8> {
    use Mood::*;
    let n = size * 2;
    let style = style % NAMES.len();
    let shell = SHELLS[style].get_or_init(|| load_shell(MESHES[style], style));
    let beat = (time * 3.).sin();
    let fly = if m == Fly { mix } else { 0. };
    let nap = if m == Nap { mix } else { 0. };
    let sneeze = if m == Sneeze {
        ease((mix - 0.44) * 9.) - ease((mix - 0.55) * 3.)
    } else {
        0.
    };
    let inhale = if m == Sneeze {
        ease(mix * 2.4) - ease((mix - 0.42) * 8.)
    } else {
        0.
    };
    let tilt = if m == Think { 0.108 * mix } else { 0. };
    let nod = if m == Type {
        0.18 + 0.035 * (time * 10.).sin()
    } else if m == Think {
        -0.145
    } else {
        0.
    };
    let root = Y(angle) * Z(0.065 * fly * beat);
    let mut s = Studio {
        n,
        depth: vec![f32::NEG_INFINITY; n * n],
        rgb: vec![0; n * n * 4],
        root,
        offset: v(0., -0.091 + fly * (0.137 + beat * 0.048), 0.),
    };
    let awake = 1. - nap;
    let face = Y((gaze.0 * 0.30 + 0.045 * (0.56 * time).sin()) * awake)
        * X(nod * mix - gaze.1 * 0.22 * awake
            + nap * (0.135 + 0.055 * (time * 1.35).sin())
            + sneeze * 0.275
            - inhale * 0.18)
        * Z(tilt + (time * 0.91).sin() * 0.011 - nap * 0.075);
    let center = v(0., 0.34, 0.);
    let breath = 0.013 * (time * 1.51).sin();
    let head = |p: Vec3| {
        center
            + face * (p - center)
            + v(
                0.018 * nap,
                breath - 0.04 * nap - 0.065 * sneeze + 0.043 * inhale,
                0.075 * nap,
            )
    };
    s.plush(
        shell,
        |p| {
            let mut q = p.lerp(head(p), ease((p.y + 0.62) * 1.65));
            let a = p.x.signum();
            let reach = [
                0.747, 0.687, 0.622, 0.763, 0.665, 0.799, 0.68, 0.679, 0.835, 0.79, 0.73, 0.831,
                0.611, 0.954, 0.7, 0.65, 0.608, 0.99, 0.886, 1.,
            ][style];
            let weight = ease((p.x.abs() - reach + 0.12) * 3.45) * ease((0.12 - p.y) * 2.85);
            let up = match m {
                Wave if a > 0. => 0.88 + 0.12 * (time * 4.).sin(),
                Fly => 1.09 + 0.29 * (time * 6.).sin(),
                Cheer => 1.32,
                Stretch => 1.05,
                Think if a > 0. => 0.45,
                _ => 0.,
            };
            if style != 19 && weight > 0. {
                let pivot = v(a * reach, -0.079, 0.);
                let action = match m {
                    Type => 0.76,
                    Think if a > 0. => 0.12,
                    Sneeze => sneeze * 0.55,
                    _ => 0.,
                };
                let delta = mix * weight;
                q = pivot + Z(a * delta * up) * X(-action * delta * 0.59) * (q - pivot);
                q = Y(-a * action * delta * 0.63) * q;
                if m == Wave && a > 0. {
                    q.z += delta * 0.105;
                }
                if m == Type {
                    q.z += delta * 0.065;
                }
                if m == Type {
                    q.y += delta * (a * 0.044 * (time * 9.).sin() - 0.067);
                }
            }
            q
        },
        style,
        dark,
    );
    let mut oval = |p, x, y, z, r, c| s.oval(p, v(x, y, z), r, c);
    let blink = if sneeze > 0.48 {
        0.
    } else if matches!(m, Nap | Cheer) {
        1. - mix
    } else {
        1. - ((time * TAU / 6.75).cos().max(0.)).powi(320)
    };
    let level = if style < 8 { 0.402 } else { 0.289 };
    let eye_color = if matches!(style, 5 | 11 | 15) {
        WHITE
    } else {
        INK
    };
    for a in [-1., 1.] {
        let pos = v(a * 0.265, level, shell.eye);
        let rot = face * Y(a * 0.274);
        if blink > 0.2 {
            oval(head(pos), 0.069, 0.089 * blink, 0.034, rot, eye_color);
            if eye_color != WHITE {
                oval(
                    head(pos + v(-0.01, 0.024 * blink, 0.032)),
                    0.019,
                    0.019 * blink,
                    0.009,
                    rot,
                    WHITE,
                );
            }
        } else {
            for j in -6..=6 {
                let u = j as f32 / 6.;
                oval(
                    head(pos + v(0.059 * u, (1. - u * u) * 0.021, 0.012 - a * u * 0.02)),
                    0.011,
                    0.011,
                    0.014,
                    rot,
                    eye_color,
                );
            }
        }
        if m == Pout && mix > 0.33 {
            oval(
                head(pos + v(0., 0.111, 0.001)),
                0.098,
                0.017,
                0.029,
                rot * Z(a * 0.43),
                eye_color,
            );
        }
    }
    if glasses {
        let bridge = shell.eye.max(shell.mouth) + 0.078;
        for a in [-1., 1.] {
            let rot = face * Y(a * 0.18);
            for i in 0..64 {
                let theta = TAU * i as f32 / 64.;
                let off = v(theta.cos() * 0.185, theta.sin() * 0.185, 0.);
                oval(
                    head(v(a * 0.265, level, bridge) + off),
                    0.031,
                    0.031,
                    0.026,
                    face,
                    0x192039,
                );
            }
            oval(
                head(v(a * 0.47, level + 0.01, bridge - 0.115)),
                0.022,
                0.024,
                0.123,
                rot,
                0x192039,
            );
        }
        oval(
            head(v(0., level + 0.015, bridge + 0.004)),
            0.105,
            0.029,
            0.025,
            face,
            0x192039,
        );
    }
    let mouth = level - 0.171;
    if style == 0 {
        oval(
            head(v(0., mouth, shell.mouth)),
            0.151,
            0.082,
            0.134,
            face,
            0xffad31,
        );
    } else {
        if style < 8 {
            oval(
                head(v(0., mouth + 0.054, shell.mouth + 0.008)),
                if style == 6 { 0.09 } else { 0.061 },
                if style == 6 { 0.091 } else { 0.043 },
                0.041,
                face,
                INK,
            );
        }
        for k in -7..=7 {
            let u = k as f32 / 7.;
            let arc = if m == Pout {
                0.057 - 0.099 * mix
            } else {
                0.057 + if m == Cheer { 0.017 * mix } else { 0. }
            };
            oval(
                head(v(
                    0.105 * u,
                    mouth - 0.033 + arc * u * u,
                    shell.mouth + 0.017,
                )),
                0.016,
                0.017,
                0.021,
                face,
                if style == 5 { INK } else { eye_color },
            );
        }
    }
    if m == Type && mix > 0.01 {
        s.laptop(mix);
    }
    let stride = (n / 36).max(1);
    for y in stride..n - stride {
        for x in stride..n - stride {
            let i = y * n + x;
            let z = s.depth[i];
            if !z.is_finite() {
                continue;
            }
            let mut shade = 0.;
            for d in [stride, stride * n, stride * (n + 1), stride * (n - 1)] {
                let a = s.depth[i + d] - z;
                let b = s.depth[i - d] - z;
                if a.is_finite() && b.is_finite() {
                    shade += ((a + b) / stride as f32 - 0.14).clamp(0., 1.);
                }
            }
            for c in &mut s.rgb[4 * i..4 * i + 3] {
                *c = (*c as f32 * (1. - shade * 0.067)) as u8;
            }
        }
    }
    let fur = (n / 240).clamp(1, 4);
    for y in fur..n - fur {
        for x in fur..n - fur {
            let i = y * n + x;
            if !s.depth[i].is_finite() {
                continue;
            }
            let seed = (i as u32).wrapping_mul(2654435769);
            if seed % 5 > 1 {
                continue;
            }
            for d in [i - n, i + n, i - 1, i + 1] {
                if s.depth[d].is_finite() {
                    continue;
                }
                let length = 1 + (seed as usize >> 16) % fur;
                for j in 1..=length {
                    let to = if d > i {
                        i + j * (d - i)
                    } else {
                        i - j * (i - d)
                    };
                    if s.depth[to].is_finite() {
                        break;
                    }
                    s.rgb.copy_within(4 * i..4 * i + 3, 4 * to);
                    s.rgb[4 * to + 3] = (150 / j) as u8;
                }
            }
        }
    }
    let mut out = vec![0; size * size * 4];
    for (i, p) in out.chunks_exact_mut(4).enumerate() {
        let start = (i / size * 2 * n + i % size * 2) * 4;
        let mut sum = [0u16; 4];
        for off in [start, start + 4, start + 4 * n, start + 4 * n + 4] {
            for c in 0..4 {
                sum[c] += if c == 3 {
                    s.rgb[off + 3] as u16
                } else {
                    (s.rgb[off + c] as u16 * s.rgb[off + 3] as u16 + 127) / 255
                };
            }
        }
        if sum[3] > 0 {
            for c in 0..3 {
                p[c] = ((sum[c] as u32 * 255 / sum[3] as u32).min(255)) as u8;
            }
            p[3] = (sum[3] / 4) as u8;
        }
    }
    out
}
struct Shell {
    vertices: Vec<Vec3>,
    triangles: Vec<[usize; 3]>,
    eye: f32,
    mouth: f32,
}
static SHELLS: [std::sync::OnceLock<Shell>; 20] = [const { std::sync::OnceLock::new() }; 20];
const MESHES: [&[u8]; 20] = [
    include_bytes!("../assets/companion/pal0.mesh"),
    include_bytes!("../assets/companion/pal1.mesh"),
    include_bytes!("../assets/companion/pal2.mesh"),
    include_bytes!("../assets/companion/pal3.mesh"),
    include_bytes!("../assets/companion/pal4.mesh"),
    include_bytes!("../assets/companion/pal5.mesh"),
    include_bytes!("../assets/companion/pal6.mesh"),
    include_bytes!("../assets/companion/pal7.mesh"),
    include_bytes!("../assets/companion/pal8.mesh"),
    include_bytes!("../assets/companion/pal9.mesh"),
    include_bytes!("../assets/companion/pal10.mesh"),
    include_bytes!("../assets/companion/pal11.mesh"),
    include_bytes!("../assets/companion/pal12.mesh"),
    include_bytes!("../assets/companion/pal13.mesh"),
    include_bytes!("../assets/companion/pal14.mesh"),
    include_bytes!("../assets/companion/pal15.mesh"),
    include_bytes!("../assets/companion/pal16.mesh"),
    include_bytes!("../assets/companion/pal17.mesh"),
    include_bytes!("../assets/companion/pal18.mesh"),
    include_bytes!("../assets/companion/pal19.mesh"),
];
fn load_shell(bytes: &[u8], style: usize) -> Shell {
    let count = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
    let (points, faces) = bytes[4..].split_at(count * 6);
    let vertices: Vec<_> = points
        .chunks_exact(6)
        .map(|p| {
            Vec3::from_array(
                [0, 2, 4].map(|i| i16::from_le_bytes([p[i], p[i + 1]]) as f32 / 18000.),
            )
        })
        .collect();
    let triangles: Vec<[usize; 3]> = faces
        .chunks_exact(6)
        .map(|f| [0, 2, 4].map(|i| u16::from_le_bytes([f[i], f[i + 1]]) as usize))
        .collect();
    let depth = |x: f32, y: f32| {
        let mut z = 0f32;
        for &[a, b, c] in &triangles {
            let start = vertices[a];
            let ab = vertices[b] - start;
            let ac = vertices[c] - start;
            let det = ab.x * ac.y - ab.y * ac.x;
            if det <= 0.0000001 {
                continue;
            }
            let d = v(x, y, 0.) - start;
            let u = (d.x * ac.y - d.y * ac.x) / det;
            let w = (d.y * ab.x - d.x * ab.y) / det;
            if u >= 0. && w >= 0. && u + w <= 1. {
                z = z.max(start.z + u * ab.z + w * ac.z);
            }
        }
        z
    };
    let height = if style < 8 { 0.402 } else { 0.289 };
    let eye = depth(0.265, height);
    let mouth = depth(0., height - 0.171);
    Shell {
        vertices,
        triangles,
        eye,
        mouth,
    }
}
fn ease(x: f32) -> f32 {
    let u = x.clamp(0., 1.);
    u * u * (3. - 2. * u)
}
fn color(c: u32) -> Vec3 {
    v((c >> 16) as f32, ((c >> 8) & 255) as f32, (c & 255) as f32)
}
impl Studio {
    fn plush(&mut self, shell: &Shell, pose: impl Fn(Vec3) -> Vec3, style: usize, dark: bool) {
        let n = self.n;
        let scale = n as f32 / 3.51;
        let mut points: Vec<_> = shell
            .vertices
            .iter()
            .map(|&p| {
                (self.root * pose(p) + self.offset) * scale + v(n as f32 * 0.5, n as f32 * 0.5, 0.)
            })
            .collect();
        let top = points.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max);
        let shift = (n as f32 - scale * 0.08 - top).min(0.);
        if shift.abs() > 0.0001 {
            self.offset.y += shift / scale;
            for p in &mut points {
                p.y += shift;
            }
        }
        let mut normals = vec![Vec3::ZERO; points.len()];
        for &[a, b, c] in &shell.triangles {
            let normal = (points[b] - points[a]).cross(points[c] - points[a]);
            for i in [a, b, c] {
                normals[i] += normal;
            }
        }
        let key = v(-0.51, 0.68, 0.524);
        for normal in &mut normals {
            *normal = normal.normalize_or_zero();
        }
        let pile = include_bytes!("../assets/companion/velour.bin");
        for &[ia, ib, ic] in &shell.triangles {
            let (a, b, c) = (points[ia], points[ib], points[ic]);
            let min = a.min(b).min(c);
            let max = a.max(b).max(c);
            let ab = b - a;
            let ac = c - a;
            let det = ab.x * ac.y - ab.y * ac.x;
            if det <= 0.00001 {
                continue;
            }
            let db = v(ac.y, -ac.x, 0.) / det;
            let dc = v(-ab.y, ab.x, 0.) / det;
            for y in min.y as usize..(max.y.ceil() as usize).min(n) {
                for x in min.x as usize..(max.x.ceil() as usize).min(n) {
                    let d = v(x as f32 + 0.5, y as f32 + 0.5, 0.) - a;
                    let f = db.dot(d);
                    let g = dc.dot(d);
                    let e = 1. - f - g;
                    if e < 0. || f < 0. || g < 0. {
                        continue;
                    }
                    let z = a.z + f * ab.z + g * ac.z;
                    let i = (n - 1 - y) * n + x;
                    if z <= self.depth[i] {
                        continue;
                    }
                    self.depth[i] = z;
                    let normal =
                        (normals[ia] * e + normals[ib] * f + normals[ic] * g).normalize_or_zero();
                    let p =
                        shell.vertices[ia] * e + shell.vertices[ib] * f + shell.vertices[ic] * g;
                    let u = ((p.x * 173. + p.z * 78.) as i32 & 255) as usize;
                    let w = ((p.y * 173. - p.z * 121.) as i32 & 255) as usize;
                    let pile_detail = pile[w * 256 + u] as f32 - 128.;
                    let fibers =
                        pile[((w * 3 + u / 3) & 255) * 256 + ((u * 2 + w / 8) & 255)] as f32 - 128.;
                    let fuzz = pile_detail * 0.17 + fibers * 0.115;
                    let base = paint(style, p);
                    let diffuse = 0.76 + 0.33 * normal.dot(key) + 0.09 * normal.z;
                    let edge = (1. - normal.z.clamp(0., 1.)).powi(3);
                    let warm = 0.08 * (-normal.y).max(0.);
                    let c = base
                        * diffuse
                        * if dark {
                            v(0.97, 0.972, 0.985)
                        } else {
                            Vec3::ONE
                        }
                        + if dark { base * 0.115 } else { base * 0.19 } * edge
                        + v(241., 164., 134.) * warm
                        + Vec3::splat(fuzz);
                    self.rgb[4 * i..4 * i + 4]
                        .copy_from_slice(&[c.x as u8, c.y as u8, c.z as u8, 255]);
                }
            }
        }
    }
}
pub const NAMES: [&str; 20] = [
    "Pico",
    "Scout",
    "Bunny",
    "Biscuit",
    "Fig",
    "Bao",
    "Koji",
    "Maple",
    "Pippin",
    "Pearl",
    "Berry",
    "Plum",
    "Carrot",
    "Tomato",
    "Radish",
    "Broccoli",
    "Miso",
    "Squash",
    "Clementine",
    "Drizzle",
];
const COATS: [u32; 20] = [
    0x293764, 0x43567f, 0xfbded8, 0xc28658, 0xe08547, 0xfff6e7, 0x98a6bc, 0xf2b556, 0xdc4356,
    0xb4cd63, 0xf2657b, 0x8256a7, 0xf58b36, 0xe84632, 0xf3d9d9, 0x78be68, 0xf3dfbe, 0xf59e35,
    0xffad38, 0x8dbdeb,
];
fn paint(id: usize, p: Vec3) -> Vec3 {
    let mut base = color(COATS[id]);
    let x = p.x.abs();
    let y = p.y;
    let front = p.z > 0.1;
    let mask = (x / 0.643).powi(2) + ((y - 0.345) / 0.574).powi(2);
    let cream = color(0xfff2d9);
    if id < 8 {
        if id == 0 && front {
            let bib = ((x - 0.183) / 0.47).powi(2) + ((y - 0.324) / 0.548).powi(2);
            let belly = (x / 0.567).powi(2) + ((y + 0.338) / 0.61).powi(2);
            base = base.lerp(cream, ease((1.045 - bib.min(belly)) * 10.));
        } else if front && id != 5 {
            base = base.lerp(cream, ease((1.045 - mask) * 11.));
        }
        if id == 0 && (y > 1.166 || y < -1.08) {
            base = color(0xffb83f);
        }
        if id == 2 && y > 1.07 && p.z > 0.081 {
            base = color(0xf6abae);
        }
        if id == 3
            && ((x - 0.55) / 0.175).powi(2) + ((y - 1.039) / 0.138).powi(2) < 1.
            && p.z > 0.125
        {
            base = color(0x8b513d);
        }
        if id == 5
            && (y > 0.91 && x > 0.24 && p.z < 0.243
                || front && ((x - 0.265) / 0.16).powi(2) + ((y - 0.4) / 0.184).powi(2) < 1.
                || x > 0.765 && y < 0.
                || y < -1.04)
        {
            base = color(0x313d56);
        }
        if id == 6 && front {
            let ear = ((x - 0.729) / 0.164).powi(2) + ((y - 0.928) / 0.171).powi(2);
            base = base.lerp(color(0xe2bbb7), ease((1. - ear) * 3.));
        }
        if id == 7 {
            base = base.lerp(
                color(0x824825),
                ease((y - 0.976) * 6.) * ease((x - 0.26) * 7.),
            );
        }
    } else {
        let top = [
            1.069, 1.226, 1.052, 0.71, 1.04, 0.744, 1.081, 0.12, 0.206, 0.773, 0.838, 2.,
        ][id - 8];
        if y > top {
            base = color(match id {
                8 if x < 0.107 => 0x735932,
                9 => 0x674d26,
                15 => 0x359361,
                16 => 0xcc4c3d,
                _ => 0x579442,
            });
            if id == 16
                && ((p.x + 0.48).powi(2) + (y - 0.92).powi(2) < 0.021
                    || (p.x - 0.32).powi(2) + (y - 1.062).powi(2) < 0.028
                    || (p.x - 0.73).powi(2) + (y - 0.593).powi(2) < 0.011)
            {
                base = cream;
            }
        }
        if id == 10
            && y < 0.065
            && y > -0.85
            && p.z > 0.23
            && ((p.x * 5.).fract().abs() - 0.5).abs() < 0.093
            && ((y * 3.9).fract().abs() - 0.5).abs() < 0.13
        {
            base = color(0xffdc94);
        }
        if id == 12
            && p.z > 0.49
            && ((y + 0.27).abs() < 0.022 && p.x < -0.13 || (y + 0.57).abs() < 0.022 && p.x > 0.14)
        {
            base = color(0xd86927);
        }
        if id == 14 {
            base = base.lerp(cream, ease((-y + 0.33) * 1.6));
        }
        if id == 17 {
            base *= 1. - 0.14 * (p.x * 11.).cos().powi(6);
        }
        if y < -1.075 {
            base *= 0.77;
        }
    }
    let cheek_y = if id < 8 { 0.23 } else { 0.123 };
    let cheek = ((x - 0.435) * 10.).powi(2) + ((y - cheek_y) * 17.).powi(2);
    if front && cheek < 1.2 {
        base = base.lerp(color(0xffb0a4), ease(1.2 - cheek) * 0.81);
    }
    base
}

impl Studio {
    fn laptop(&mut self, mix: f32) {
        let scale = self.n as f32 / 3.51;
        let base = v(0., -1.259 - 0.9 * (1. - mix), 0.957);
        for lid in [false, true] {
            let pitch = if lid {
                0.19
            } else {
                std::f32::consts::FRAC_PI_2
            };
            let rot = self.root * X(pitch);
            let origin =
                self.root * (base + if lid { v(0., 0.39, 0.42) } else { Vec3::ZERO }) + self.offset;
            let inv = rot.transpose();
            let ray = inv.z_axis;
            let half = if lid {
                v(0.726, 0.369, 0.023)
            } else {
                v(0.735, 0.386, 0.043)
            };
            let span =
                rot.x_axis.abs() * half.x + rot.y_axis.abs() * half.y + rot.z_axis.abs() * half.z;
            let screen = |a: f32| ((a + 1.755) * scale).clamp(0., self.n as f32) as usize;
            for y in screen(origin.y - span.y)..screen(origin.y + span.y) {
                for x in screen(origin.x - span.x)..screen(origin.x + span.x) {
                    let start = inv
                        * (v(
                            (x as f32 + 0.5) / scale - 1.755,
                            (y as f32 + 0.5) / scale - 1.755,
                            0.,
                        ) - origin);
                    let i = (self.n - 1 - y) * self.n + x;
                    for axis in 0..3 {
                        if ray[axis].abs() < 0.0001 {
                            continue;
                        }
                        let z = (half[axis] * ray[axis].signum() - start[axis]) / ray[axis];
                        if z * scale <= self.depth[i] {
                            continue;
                        }
                        let p = start + z * ray;
                        let q = p.abs();
                        let edge = (q.x - half.x + 0.058)
                            .max(0.)
                            .hypot((q.y - half.y + 0.058).max(0.));
                        if q.z > half.z + 0.0001 || edge > 0.0581 {
                            continue;
                        }
                        let mut c = if axis != 2 {
                            color(0x566779)
                        } else if edge > 0.049 {
                            color(0xeaf1fa)
                        } else {
                            color(0xa5b6c9) + Vec3::splat(33. * p.y + 12. * p.x)
                        };
                        if lid && axis == 2 {
                            if ray.z > 0. {
                                if (q.x - 0.033).max(0.).hypot((q.y - 0.033).max(0.)) < 0.029 {
                                    c = color(0x364c65);
                                }
                                if ((q.x - 0.024).powi(2) + p.y.powi(2)) < 0.000082 {
                                    c = color(0xf7fbff);
                                }
                            } else if q.x < 0.706 && q.y < 0.345 {
                                c = color(0x172535);
                                if q.x < 0.666 && q.y < 0.31 {
                                    c = color(0x233e5e) + v(12., 34., 73.) * (p.y + 0.5);
                                }
                            }
                        } else if !lid && axis == 2 && ray.z < 0. {
                            if q.x < 0.637
                                && p.y > -0.315
                                && p.y < 0.065
                                && (p.x * 11.).fract().abs() < 0.85
                                && ((p.y + 0.315) * 13.).fract() < 0.81
                            {
                                c = color(0x263140);
                            }
                            if q.x < 0.217 && (p.y - 0.211).abs() < 0.119 {
                                c = color(0x93a8bc);
                            }
                        } else if !lid && axis == 1 && q.x < 0.133 && p.z < 0. {
                            c = color(0x334456);
                        }
                        self.depth[i] = z * scale;
                        self.rgb[4 * i..4 * i + 4]
                            .copy_from_slice(&[c.x as u8, c.y as u8, c.z as u8, 255]);
                    }
                }
            }
        }
    }
}
