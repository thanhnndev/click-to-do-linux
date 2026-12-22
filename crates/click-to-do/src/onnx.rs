//! ONNX reader without dependencies: nodes with their attributes (tensor values included), initializers of any of the
//! types the segmentation models use, and the graph's inputs and outputs.

use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Data {
    F(Vec<f32>),
    I(Vec<i64>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tensor {
    pub dims: Vec<usize>,
    pub data: Data,
}

impl Tensor {
    pub fn f(dims: Vec<usize>, data: Vec<f32>) -> Tensor {
        assert_eq!(dims.iter().product::<usize>(), data.len(), "{dims:?}");
        Tensor {
            dims,
            data: Data::F(data),
        }
    }
    pub fn i(dims: Vec<usize>, data: Vec<i64>) -> Tensor {
        assert_eq!(dims.iter().product::<usize>(), data.len(), "{dims:?}");
        Tensor {
            dims,
            data: Data::I(data),
        }
    }
    pub fn floats(&self) -> &[f32] {
        match &self.data {
            Data::F(v) => v,
            Data::I(_) => panic!("integer tensor where floats are expected"),
        }
    }
    pub fn ints(&self) -> &[i64] {
        match &self.data {
            Data::I(v) => v,
            Data::F(_) => panic!("float tensor where integers are expected"),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Attr {
    pub i: Option<i64>,
    pub f: Option<f32>,
    pub s: Option<String>,
    pub t: Option<Tensor>,
    pub ints: Vec<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct Node {
    pub op: String,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub attrs: HashMap<String, Attr>,
}

impl Node {
    pub fn int(&self, k: &str, default: i64) -> i64 {
        self.attrs.get(k).and_then(|a| a.i).unwrap_or(default)
    }
    pub fn ints(&self, k: &str) -> Option<&[i64]> {
        self.attrs.get(k).map(|a| a.ints.as_slice())
    }
    pub fn float(&self, k: &str, default: f32) -> f32 {
        self.attrs.get(k).and_then(|a| a.f).unwrap_or(default)
    }
    pub fn str(&self, k: &str) -> Option<&str> {
        self.attrs.get(k).and_then(|a| a.s.as_deref())
    }
}

#[derive(Debug, Default)]
pub struct Model {
    pub nodes: Vec<Node>,
    pub inits: HashMap<String, Tensor>,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
}

enum Val<'a> {
    Var(u64),
    Bytes(&'a [u8]),
    Fixed32([u8; 4]),
    Fixed64,
}

fn varint(b: &[u8], i: &mut usize) -> Result<u64, String> {
    let (mut r, mut s) = (0u64, 0);
    loop {
        let c = *b.get(*i).ok_or("truncated varint")?;
        *i += 1;
        r |= ((c & 0x7f) as u64) << s;
        if c < 0x80 {
            return Ok(r);
        }
        s += 7;
        if s > 63 {
            return Err("varint too long".into());
        }
    }
}

fn fields(b: &[u8]) -> Result<Vec<(u64, Val<'_>)>, String> {
    let mut out = Vec::new();
    let mut i = 0;
    let take = |i: &mut usize, n: usize| -> Result<&[u8], String> {
        let end = i.checked_add(n).ok_or("length overflow")?;
        let s = b.get(*i..end).ok_or("truncated field")?;
        *i = end;
        Ok(s)
    };
    while i < b.len() {
        let k = varint(b, &mut i)?;
        let v = match k & 7 {
            0 => Val::Var(varint(b, &mut i)?),
            1 => {
                take(&mut i, 8)?;
                Val::Fixed64
            }
            2 => {
                let n = varint(b, &mut i)? as usize;
                Val::Bytes(take(&mut i, n)?)
            }
            5 => {
                let s = take(&mut i, 4)?;
                Val::Fixed32([s[0], s[1], s[2], s[3]])
            }
            t => return Err(format!("wire type {t}")),
        };
        out.push((k >> 3, v));
    }
    Ok(out)
}

fn packed(b: &[u8]) -> Result<Vec<i64>, String> {
    let (mut i, mut v) = (0, Vec::new());
    while i < b.len() {
        v.push(varint(b, &mut i)? as i64);
    }
    Ok(v)
}

fn string(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn f32s(b: &[u8]) -> Vec<f32> {
    b.as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

fn tensor(b: &[u8]) -> Result<(String, Tensor), String> {
    let (mut name, mut dims, mut dt, mut raw) = (String::new(), Vec::new(), 0, None);
    let (mut fl, mut il) = (Vec::new(), Vec::new());
    for (f, v) in fields(b)? {
        match (f, v) {
            (1, Val::Var(x)) => dims.push(x as i64),
            (1, Val::Bytes(s)) => dims.extend(packed(s)?),
            (2, Val::Var(x)) => dt = x,
            (4, Val::Bytes(s)) => fl.extend(f32s(s)),
            (4, Val::Fixed32(x)) => fl.push(f32::from_le_bytes(x)),
            (5 | 7, Val::Bytes(s)) => il.extend(packed(s)?),
            (5 | 7, Val::Var(x)) => il.push(x as i64),
            (8, Val::Bytes(s)) => name = string(s),
            (9, Val::Bytes(s)) => raw = Some(s),
            _ => {}
        }
    }
    let data = match (dt, raw) {
        (1, Some(r)) => Data::F(f32s(r)),
        (1, None) => Data::F(fl),
        (7, Some(r)) => Data::I(
            r.as_chunks::<8>()
                .0
                .iter()
                .map(|c| i64::from_le_bytes(*c))
                .collect(),
        ),
        (6, Some(r)) => Data::I(
            r.as_chunks::<4>()
                .0
                .iter()
                .map(|c| i32::from_le_bytes(*c) as i64)
                .collect(),
        ),
        (6 | 7, None) => Data::I(il),
        (t, _) => return Err(format!("{name}: tensor type {t}")),
    };
    let dims: Vec<usize> = dims.into_iter().map(|d| d as usize).collect();
    let n = match &data {
        Data::F(v) => v.len(),
        Data::I(v) => v.len(),
    };
    if dims.iter().product::<usize>() != n {
        return Err(format!("{name}: {n} values for {dims:?}"));
    }
    Ok((name, Tensor { dims, data }))
}

fn attr(b: &[u8]) -> Result<(String, Attr), String> {
    let (mut name, mut a) = (String::new(), Attr::default());
    for (f, v) in fields(b)? {
        match (f, v) {
            (1, Val::Bytes(s)) => name = string(s),
            (2, Val::Fixed32(x)) => a.f = Some(f32::from_le_bytes(x)),
            (3, Val::Var(x)) => a.i = Some(x as i64),
            (4, Val::Bytes(s)) => a.s = Some(string(s)),
            (5, Val::Bytes(s)) => a.t = Some(tensor(s)?.1),
            (8, Val::Var(x)) => a.ints.push(x as i64),
            (8, Val::Bytes(s)) => a.ints.extend(packed(s)?),
            _ => {}
        }
    }
    Ok((name, a))
}

fn node(b: &[u8]) -> Result<Node, String> {
    let mut n = Node::default();
    for (f, v) in fields(b)? {
        match (f, v) {
            (1, Val::Bytes(s)) => n.inputs.push(string(s)),
            (2, Val::Bytes(s)) => n.outputs.push(string(s)),
            (4, Val::Bytes(s)) => n.op = string(s),
            (5, Val::Bytes(s)) => {
                let (k, a) = attr(s)?;
                n.attrs.insert(k, a);
            }
            _ => {}
        }
    }
    Ok(n)
}

fn value_name(b: &[u8]) -> Result<String, String> {
    Ok(fields(b)?
        .into_iter()
        .find_map(|(f, v)| match (f, v) {
            (1, Val::Bytes(s)) => Some(string(s)),
            _ => None,
        })
        .unwrap_or_default())
}

pub fn load(bytes: &[u8]) -> Result<Model, String> {
    let mut m = Model::default();
    let graph = fields(bytes)?
        .into_iter()
        .find_map(|(f, v)| match (f, v) {
            (7, Val::Bytes(s)) => Some(s),
            _ => None,
        })
        .ok_or("no graph in the file")?;
    for (f, v) in fields(graph)? {
        match (f, v) {
            (1, Val::Bytes(s)) => m.nodes.push(node(s)?),
            (5, Val::Bytes(s)) => {
                let (k, t) = tensor(s)?;
                m.inits.insert(k, t);
            }
            (11, Val::Bytes(s)) => m.inputs.push(value_name(s)?),
            (12, Val::Bytes(s)) => m.outputs.push(value_name(s)?),
            _ => {}
        }
    }
    m.inputs.retain(|i| !m.inits.contains_key(i));
    Ok(m)
}
