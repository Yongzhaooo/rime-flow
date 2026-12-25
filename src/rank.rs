//! Small INT8 character transformer that scores whole-sentence candidates.
//! Reads the safetensors file of metasequoiaime/chinese-ime-lm (weights: Apache-2.0).
use super::pack::Bytes;
use std::{collections::HashMap, io, ops::Range, path::Path, sync::Arc};

/// INT8 weights, left where they are in the model file.
struct Weights(Arc<Bytes>, Range<usize>);
impl std::ops::Deref for Weights {
    type Target = [i8];
    fn deref(&self) -> &[i8] {
        let bytes = &self.0[self.1.clone()];
        // SAFETY: i8 and u8 have the same size and alignment, and every value is valid.
        unsafe { std::slice::from_raw_parts(bytes.as_ptr().cast(), bytes.len()) }
    }
}
struct Mat {
    w: Weights,
    scale: Vec<f32>,
    bias: Vec<f32>,
    cols: usize,
}
struct Block {
    ln1: [Vec<f32>; 2],
    qkv: Mat,
    proj: Mat,
    ln2: [Vec<f32>; 2],
    fc: Mat,
    out: Mat,
}

pub struct Model {
    dim: usize,
    heads: usize,
    positions: usize,
    tanh_gelu: bool,
    normalized: bool,
    index: HashMap<char, u32>,
    tok: Mat,
    pos: Vec<f32>,
    blocks: Vec<Block>,
    lnf: [Vec<f32>; 2],
    gelu: Vec<f32>,
}

const GELU_RANGE: f32 = 8.0;
const GELU_STEPS: usize = 4096;

impl Model {
    pub fn load(bytes: &[u8]) -> Option<Self> {
        Self::read(Bytes::Owned(bytes.to_vec()))
    }
    pub fn open(path: &Path) -> io::Result<Self> {
        Self::read(Bytes::open(path)?).ok_or_else(|| io::ErrorKind::InvalidData.into())
    }
    fn read(file: Bytes) -> Option<Self> {
        let file = Arc::new(file);
        let bytes: &[u8] = &file;
        let n = u64::from_le_bytes(bytes.get(..8)?.try_into().ok()?) as usize;
        let end = n.checked_add(8)?;
        let head: serde_json::Value = serde_json::from_slice(bytes.get(8..end)?).ok()?;
        let data = &bytes[end..];
        let meta = head.get("__metadata__")?;
        let cfg: serde_json::Value = serde_json::from_str(meta.get("config")?.as_str()?).ok()?;
        let vocab: Vec<String> = serde_json::from_str(meta.get("vocab")?.as_str()?).ok()?;
        let num = |k: &str| cfg.get(k).and_then(|v| v.as_u64()).map(|v| v as usize);
        let (dim, heads, layers, positions) = (
            num("n_embd")?,
            num("n_head")?,
            num("n_layer")?,
            num("context")?,
        );
        if dim == 0
            || dim % 16 != 0
            || dim > 4096
            || heads == 0
            || dim % heads != 0
            || layers > 64
            || positions > 4096
            || vocab.len() < 3
        {
            return None;
        }
        let raw = |name: &str, ty: &str, want: usize| -> Option<(Range<usize>, &[u8])> {
            let e = head.get(name)?;
            let o = e.get("data_offsets")?;
            let range = o.get(0)?.as_u64()? as usize..o.get(1)?.as_u64()? as usize;
            let s = data.get(range.clone())?;
            let size = match ty {
                "F32" => 4,
                _ => 1,
            };
            (e.get("dtype")?.as_str()? == ty && s.len() == want * size)
                .then_some((end + range.start..end + range.end, s))
        };
        let floats = |name: &str, want: usize| -> Option<Vec<f32>> {
            Some(
                raw(name, "F32", want)?
                    .1
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_le_bytes(*b))
                    .collect(),
            )
        };
        let mat = |name: &str, rows: usize, cols: usize, bias: bool| -> Option<Mat> {
            Some(Mat {
                w: Weights(
                    file.clone(),
                    raw(&format!("{name}.weight"), "I8", rows * cols)?.0,
                ),
                scale: floats(&format!("{name}.weight.scale"), rows)?,
                bias: if bias {
                    floats(&format!("{name}.bias"), rows)?
                } else {
                    vec![0.0; rows]
                },
                cols,
            })
        };
        let norm = |name: &str| {
            Some([
                floats(&format!("{name}.weight"), dim)?,
                floats(&format!("{name}.bias"), dim)?,
            ])
        };
        let mut blocks = Vec::new();
        for l in 0..layers {
            let p = |s: &str| format!("blocks.{l}.{s}");
            blocks.push(Block {
                ln1: norm(&p("ln1"))?,
                qkv: mat(&p("qkv"), 3 * dim, dim, true)?,
                proj: mat(&p("proj"), dim, dim, true)?,
                ln2: norm(&p("ln2"))?,
                fc: mat(&p("fc"), 4 * dim, dim, true)?,
                out: mat(&p("out"), dim, 4 * dim, true)?,
            });
        }
        let flag = |k: &str| cfg.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
        let tanh_gelu = flag("gelu_tanh");
        let gelu = (0..=GELU_STEPS + 1)
            .map(|i| {
                let x = (i as f64 / GELU_STEPS as f64 * 2.0 - 1.0) * GELU_RANGE as f64;
                let phi = if tanh_gelu {
                    0.5 * (1.0
                        + ((2.0 / std::f64::consts::PI).sqrt() * (x + 0.044715 * x * x * x)).tanh())
                } else {
                    0.5 * (1.0 + erf(x / std::f64::consts::SQRT_2))
                };
                (x * phi) as f32
            })
            .collect();
        Some(Model {
            dim,
            heads,
            positions,
            tanh_gelu,
            normalized: flag("self_normalized"),
            index: vocab
                .iter()
                .enumerate()
                .filter_map(|(i, s)| {
                    let mut c = s.chars();
                    match (c.next(), c.next()) {
                        (Some(a), None) => Some((a, i as u32)),
                        _ => None,
                    }
                })
                .collect(),
            tok: mat("tok", vocab.len(), dim, false)?,
            pos: floats("pos.weight", positions * dim)?,
            blocks,
            lnf: norm("ln_f")?,
            gelu,
        })
    }
    fn gelu(&self, x: &mut [f32]) {
        for v in x {
            *v = if *v >= GELU_RANGE - 0.01 {
                *v
            } else if *v <= -GELU_RANGE {
                0.0
            } else {
                let t = (*v + GELU_RANGE) * (GELU_STEPS as f32 / (2.0 * GELU_RANGE));
                let i = t as usize;
                let f = t - i as f32;
                self.gelu[i] * (1.0 - f) + self.gelu[i + 1] * f
            };
        }
    }
    pub fn describe(&self) -> String {
        format!(
            "dim {} layers {} tanh {} self-normalized {} kernel {}",
            self.dim,
            self.blocks.len(),
            self.tanh_gelu,
            self.normalized,
            kernel_name()
        )
    }
}

fn erf(x: f64) -> f64 {
    let t = 1.0 / (1.0 + 0.3275911 * x.abs());
    let y = 1.0
        - t * (0.254829592
            + t * (-0.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429))))
            * (-x * x).exp();
    y.copysign(x)
}

/// The states of every prefix scored since the last reset. Typing one more key mostly asks about
/// prefixes that are already here, so only new characters are run.
pub struct Ranker {
    nodes: Vec<(u32, u32, u32)>,
    children: HashMap<(u32, u32), u32>,
    kv: Vec<f32>,
    hidden: Vec<f32>,
    norm: Vec<f32>,
    pub runs: usize,
}

const NONE: u32 = u32::MAX;
const BOS: u32 = 2;
const UNK: u32 = 1;
const MOST_NODES: usize = 512;
/// Context is cut in steps, so that a growing context keeps its positions and its states.
const CONTEXT: usize = 48;
const CONTEXT_STEP: usize = 24;

impl Default for Ranker {
    fn default() -> Self {
        Self::new()
    }
}

impl Ranker {
    pub fn new() -> Self {
        Ranker {
            nodes: vec![],
            children: HashMap::new(),
            kv: vec![],
            hidden: vec![],
            norm: vec![],
            runs: 0,
        }
    }
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.children.clear();
        self.kv.clear();
        self.hidden.clear();
        self.norm.clear();
    }

    /// Mean log-probability per character of each candidate after `context`.
    pub fn score<S: AsRef<str>>(&mut self, m: &Model, context: &str, cands: &[S]) -> Vec<f32> {
        let id = |c: char| m.index.get(&c).copied().unwrap_or(UNK);
        let ctx: Vec<u32> = context.chars().map(id).collect();
        let cut = if ctx.len() > CONTEXT {
            (ctx.len() - CONTEXT).div_ceil(CONTEXT_STEP) * CONTEXT_STEP
        } else {
            0
        };
        let room = m.positions.saturating_sub(CONTEXT + 2);
        let tails: Vec<Vec<u32>> = cands
            .iter()
            .map(|c| c.as_ref().chars().take(room).map(id).collect())
            .collect();
        let need = ctx.len() - cut + 1 + tails.iter().map(Vec::len).sum::<usize>();
        if self.nodes.len() + need > MOST_NODES {
            self.clear();
        }
        let first = self.nodes.len();
        let mut at = self.child(NONE, BOS);
        for &t in &ctx[cut..] {
            at = self.child(at, t);
        }
        let paths: Vec<Vec<u32>> = tails
            .iter()
            .map(|t| {
                let mut p = Vec::with_capacity(t.len());
                let mut n = at;
                for (i, &c) in t.iter().enumerate() {
                    p.push(n);
                    if i + 1 < t.len() {
                        n = self.child(n, c);
                    }
                }
                p
            })
            .collect();
        self.run(m, first);
        let d = m.dim;
        tails
            .iter()
            .zip(&paths)
            .map(|(t, p)| {
                if t.is_empty() {
                    return f32::NEG_INFINITY;
                }
                let s: f32 = t
                    .iter()
                    .zip(p)
                    .map(|(&c, &n)| {
                        let h = &self.hidden[n as usize * d..][..d];
                        let c = c as usize;
                        h.iter()
                            .zip(&m.tok.w[c * d..][..d])
                            .map(|(a, &b)| a * b as f32)
                            .sum::<f32>()
                            * m.tok.scale[c]
                            - self.norm[n as usize]
                    })
                    .sum();
                s / t.len() as f32
            })
            .collect()
    }
    fn child(&mut self, parent: u32, token: u32) -> u32 {
        if let Some(&n) = self.children.get(&(parent, token)) {
            return n;
        }
        let n = self.nodes.len() as u32;
        let depth = if parent == NONE {
            0
        } else {
            self.nodes[parent as usize].1 + 1
        };
        self.nodes.push((parent, depth, token));
        self.children.insert((parent, token), n);
        n
    }
    fn run(&mut self, m: &Model, first: usize) {
        let (d, n, layers) = (m.dim, self.nodes.len() - first, m.blocks.len());
        if n == 0 {
            return;
        }
        self.runs += n;
        let width = 2 * d * layers;
        self.kv.resize(self.nodes.len() * width, 0.0);
        let mut x = vec![0.0f32; n * d];
        for (row, &(_, depth, t)) in x.chunks_exact_mut(d).zip(&self.nodes[first..]) {
            let (t, p) = (t as usize, (depth as usize).min(m.positions - 1));
            for (i, v) in row.iter_mut().enumerate() {
                *v = m.tok.w[t * d + i] as f32 * m.tok.scale[t] + m.pos[p * d + i];
            }
        }
        let (mut a, mut b, mut q8) = (vec![0.0f32; n * d], vec![0.0f32; n * 4 * d], Vec::new());
        let (mut path, mut att) = (Vec::new(), Vec::new());
        let (hw, hs) = (d / m.heads, 1.0 / ((d / m.heads) as f32).sqrt());
        for (l, bl) in m.blocks.iter().enumerate() {
            layer_norm(&x, &bl.ln1, d, &mut a);
            linear(&a, &bl.qkv, &mut b[..n * 3 * d], &mut q8);
            for i in 0..n {
                let o = (first + i) * width + 2 * d * l;
                self.kv[o..o + 2 * d].copy_from_slice(&b[i * 3 * d + d..(i + 1) * 3 * d]);
            }
            a.fill(0.0);
            for i in 0..n {
                path.clear();
                let mut p = (first + i) as u32;
                while p != NONE {
                    path.push(p as usize * width + 2 * d * l);
                    p = self.nodes[p as usize].0;
                }
                for h in 0..m.heads {
                    let q = &b[i * 3 * d + h * hw..][..hw];
                    att.clear();
                    att.extend(
                        path.iter()
                            .map(|&o| dot(q, &self.kv[o + h * hw..][..hw]) * hs),
                    );
                    let top = att.iter().copied().fold(f32::MIN, f32::max);
                    let mut sum = 0.0;
                    for v in &mut att {
                        *v = (*v - top).exp();
                        sum += *v;
                    }
                    let target = &mut a[i * d + h * hw..][..hw];
                    for (&w, &o) in att.iter().zip(&path) {
                        let w = w / sum;
                        if w < 1e-6 {
                            continue;
                        }
                        for (t, &v) in target.iter_mut().zip(&self.kv[o + d + h * hw..][..hw]) {
                            *t += w * v;
                        }
                    }
                }
            }
            linear(&a, &bl.proj, &mut b[..n * d], &mut q8);
            for (v, w) in x.iter_mut().zip(&b) {
                *v += w;
            }
            layer_norm(&x, &bl.ln2, d, &mut a);
            linear(&a, &bl.fc, &mut b, &mut q8);
            m.gelu(&mut b);
            linear(&b, &bl.out, &mut a, &mut q8);
            for (v, w) in x.iter_mut().zip(&a) {
                *v += w;
            }
        }
        self.hidden.resize(self.nodes.len() * d, 0.0);
        layer_norm(&x, &m.lnf, d, &mut self.hidden[first * d..]);
        self.norm.resize(self.nodes.len(), 0.0);
        if !m.normalized {
            let v = m.tok.scale.len();
            let mut z = vec![0.0; n * v];
            linear(&self.hidden[first * d..], &m.tok, &mut z, &mut q8);
            for (i, r) in z.chunks_exact(v).enumerate() {
                let t = r.iter().copied().fold(f32::MIN, f32::max);
                self.norm[first + i] = t + r.iter().map(|x| (x - t).exp()).sum::<f32>().ln();
            }
        }
    }
}

fn layer_norm(x: &[f32], p: &[Vec<f32>; 2], d: usize, out: &mut [f32]) {
    for (s, t) in x.chunks_exact(d).zip(out.chunks_exact_mut(d)) {
        let mean = sum8(s, |v| v) / d as f32;
        let var = sum8(s, |v| (v - mean) * (v - mean)) / d as f32;
        let inv = 1.0 / (var + 1e-5).sqrt();
        for i in 0..d {
            t[i] = (s[i] - mean) * inv * p[0][i] + p[1][i];
        }
    }
}
#[inline(always)]
fn sum8(x: &[f32], f: impl Fn(f32) -> f32) -> f32 {
    let mut a = [0.0f32; 16];
    for c in x.as_chunks::<16>().0 {
        for i in 0..16 {
            a[i] += f(c[i]);
        }
    }
    a.iter().sum()
}
#[inline(always)]
fn dot(x: &[f32], y: &[f32]) -> f32 {
    let mut a = [0.0f32; 16];
    for (p, q) in x.as_chunks::<16>().0.iter().zip(y.as_chunks::<16>().0) {
        for i in 0..16 {
            a[i] += p[i] * q[i];
        }
    }
    a.iter().sum()
}

/// `out = x * W^T + b`, with each input row quantized to INT8 on the fly.
fn linear(x: &[f32], m: &Mat, out: &mut [f32], q8: &mut Vec<i8>) {
    let (c, r) = (m.cols, m.scale.len());
    q8.resize(c, 0);
    for (row, o) in x.chunks_exact(c).zip(out.chunks_exact_mut(r)) {
        let mut top = [0.0f32; 16];
        for v in row.as_chunks::<16>().0 {
            for i in 0..16 {
                let a = v[i].abs();
                if a > top[i] {
                    top[i] = a;
                }
            }
        }
        let top = top.iter().copied().fold(0.0f32, f32::max);
        if top == 0.0 {
            o.copy_from_slice(&m.bias);
            continue;
        }
        let inv = 127.0 / top;
        for (q, &v) in q8.iter_mut().zip(row) {
            let y = v * inv;
            *q = (y + 0.5f32.copysign(y)) as i8;
        }
        let s = top / 127.0;
        for (k, o4) in o.chunks_mut(4).enumerate() {
            let k = k * 4;
            if o4.len() == 4 {
                let t = dot4(q8, &m.w[k * c..(k + 4) * c]);
                for i in 0..4 {
                    o4[i] = t[i] as f32 * (s * m.scale[k + i]) + m.bias[k + i];
                }
            } else {
                for (i, v) in o4.iter_mut().enumerate() {
                    let t: i32 = q8
                        .iter()
                        .zip(&m.w[(k + i) * c..])
                        .map(|(&a, &b)| a as i32 * b as i32)
                        .sum();
                    *v = t as f32 * (s * m.scale[k + i]) + m.bias[k + i];
                }
            }
        }
    }
}

fn plain4(q: &[i8], w: &[i8]) -> [i32; 4] {
    let c = q.len();
    std::array::from_fn(|r| {
        q.iter()
            .zip(&w[r * c..(r + 1) * c])
            .map(|(&a, &b)| a as i32 * b as i32)
            .sum()
    })
}

#[cfg(target_arch = "aarch64")]
fn fast() -> bool {
    std::arch::is_aarch64_feature_detected!("dotprod")
}
#[cfg(target_arch = "x86_64")]
fn fast() -> bool {
    is_x86_feature_detected!("avx2")
}
pub fn kernel_name() -> &'static str {
    if fast() {
        if cfg!(target_arch = "aarch64") {
            "sdot"
        } else {
            "avx2"
        }
    } else {
        "plain"
    }
}

/// Four weight rows against one input. `w` holds four rows of `q.len()` values, a multiple of 16.
#[inline]
fn dot4(q: &[i8], w: &[i8]) -> [i32; 4] {
    assert!(w.len() == 4 * q.len() && q.len().is_multiple_of(16));
    // SAFETY: the feature was detected and the lengths were checked.
    if fast() {
        unsafe { simd4(q, w) }
    } else {
        plain4(q, w)
    }
}
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn simd4(q: &[i8], w: &[i8]) -> [i32; 4] {
    use std::arch::{aarch64::*, asm};
    let c = q.len();
    let mut s = [vdupq_n_s32(0); 8];
    let mut i = 0;
    while i < c {
        let half = (i / 16) & 1;
        let a = vld1q_s8(q.as_ptr().add(i));
        for r in 0..4 {
            let b = vld1q_s8(w.as_ptr().add(r * c + i));
            asm!("sdot {0:v}.4s, {1:v}.16b, {2:v}.16b", inout(vreg) s[half * 4 + r], in(vreg) a, in(vreg) b, options(pure, nomem, nostack, preserves_flags));
        }
        i += 16;
    }
    std::array::from_fn(|r| vaddvq_s32(vaddq_s32(s[r], s[r + 4])))
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn simd4(q: &[i8], w: &[i8]) -> [i32; 4] {
    use std::arch::x86_64::*;
    let c = q.len();
    let one = _mm256_set1_epi16(1);
    let mut s = [_mm256_setzero_si256(); 4];
    let mut i = 0;
    while i + 32 <= c {
        let a = _mm256_loadu_si256(q.as_ptr().add(i) as *const __m256i);
        let u = _mm256_abs_epi8(a);
        for (r, sum) in s.iter_mut().enumerate() {
            let b = _mm256_loadu_si256(w.as_ptr().add(r * c + i) as *const __m256i);
            *sum = _mm256_add_epi32(
                *sum,
                _mm256_madd_epi16(_mm256_maddubs_epi16(u, _mm256_sign_epi8(b, a)), one),
            );
        }
        i += 32;
    }
    std::array::from_fn(|r| {
        let mut t = [0i32; 8];
        _mm256_storeu_si256(t.as_mut_ptr() as *mut __m256i, s[r]);
        let mut v: i32 = t.iter().sum();
        for j in i..c {
            v += q[j] as i32 * w[r * c + j] as i32;
        }
        v
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kernels_agree() {
        let mut s = 7u32;
        let mut r = || {
            s = s.wrapping_mul(1103515245).wrapping_add(12345);
            ((s >> 16) % 255) as i32 as i16 as i32 - 127
        };
        for n in [16, 256, 1024] {
            let q: Vec<i8> = (0..n).map(|_| r() as i8).collect();
            let w: Vec<i8> = (0..4 * n).map(|_| r() as i8).collect();
            assert_eq!(dot4(&q, &w), plain4(&q, &w));
        }
    }
}
