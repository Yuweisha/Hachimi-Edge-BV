//! 最小 MessagePack 解码器：只解析游戏响应里出现的类型，用于插件内部解算数值。
//!
//! 不追求完备，遇到未知类型返回 None，调用方按"解析失败"处理。

#[derive(Debug, Clone)]
pub enum Mp {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Bin(Vec<u8>),
    Arr(Vec<Mp>),
    Map(Vec<(Mp, Mp)>),
}

impl Mp {
    pub fn get(&self, key: &str) -> Option<&Mp> {
        if let Mp::Map(entries) = self {
            for (k, v) in entries {
                if let Mp::Str(s) = k {
                    if s == key {
                        return Some(v);
                    }
                }
            }
        }
        None
    }

    pub fn path(&self, keys: &[&str]) -> Option<&Mp> {
        let mut cur = self;
        for key in keys {
            cur = cur.get(key)?;
        }
        Some(cur)
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Mp::Int(v) => Some(*v),
            Mp::Float(v) => Some(*v as i64),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Mp::Int(v) => Some(*v as f64),
            Mp::Float(v) => Some(*v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Mp::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.pos + n > self.buf.len() {
            return None;
        }
        let slice = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Some(slice)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|s| s[0])
    }

    fn be(&mut self, n: usize) -> Option<u64> {
        let slice = self.take(n)?;
        let mut v: u64 = 0;
        for b in slice {
            v = (v << 8) | (*b as u64);
        }
        Some(v)
    }

    fn value(&mut self, depth: usize) -> Option<Mp> {
        if depth > 64 {
            return None;
        }
        let marker = self.u8()?;
        Some(match marker {
            0x00..=0x7f => Mp::Int(marker as i64),
            // negative fixint：-32..-1（游戏用 -1 表示未定，漏掉会整份解析失败）
            0xe0..=0xff => Mp::Int(marker as i8 as i64),
            0x80..=0x8f => {
                let n = (marker & 0x0f) as usize;
                let mut entries = Vec::with_capacity(n);
                for _ in 0..n {
                    let k = self.value(depth + 1)?;
                    let v = self.value(depth + 1)?;
                    entries.push((k, v));
                }
                Mp::Map(entries)
            }
            0x90..=0x9f => {
                let n = (marker & 0x0f) as usize;
                let mut items = Vec::with_capacity(n.min(4096));
                for _ in 0..n {
                    items.push(self.value(depth + 1)?);
                }
                Mp::Arr(items)
            }
            0xa0..=0xbf => {
                let n = (marker & 0x1f) as usize;
                let raw = self.take(n)?;
                Mp::Str(String::from_utf8_lossy(raw).to_string())
            }
            0xc0 => Mp::Nil,
            0xc2 => Mp::Bool(false),
            0xc3 => Mp::Bool(true),
            0xc4 => {
                let n = self.u8()? as usize;
                Mp::Bin(self.take(n)?.to_vec())
            }
            0xc5 => {
                let n = self.be(2)? as usize;
                Mp::Bin(self.take(n)?.to_vec())
            }
            0xc6 => {
                let n = self.be(4)? as usize;
                Mp::Bin(self.take(n)?.to_vec())
            }
            0xca => {
                let bits = self.be(4)? as u32;
                Mp::Float(f32::from_bits(bits) as f64)
            }
            0xcb => {
                let bits = self.be(8)?;
                Mp::Float(f64::from_bits(bits))
            }
            0xcc => Mp::Int(self.u8()? as i64),
            0xcd => Mp::Int(self.be(2)? as i64),
            0xce => Mp::Int(self.be(4)? as i64),
            0xcf => Mp::Int(self.be(8)? as i64),
            0xd0 => Mp::Int(self.take(1)?[0] as i8 as i64),
            0xd1 => Mp::Int(self.be(2)? as u16 as i16 as i64),
            0xd2 => Mp::Int(self.be(4)? as u32 as i32 as i64),
            0xd3 => Mp::Int(self.be(8)? as i64),
            // ext 家族：直接跳过载荷（游戏用不到其内容）
            0xc7 => {
                let n = self.u8()? as usize;
                self.u8()?;
                Mp::Bin(self.take(n)?.to_vec())
            }
            0xc8 => {
                let n = self.be(2)? as usize;
                self.u8()?;
                Mp::Bin(self.take(n)?.to_vec())
            }
            0xc9 => {
                let n = self.be(4)? as usize;
                self.u8()?;
                Mp::Bin(self.take(n)?.to_vec())
            }
            0xd4 => {
                self.u8()?;
                Mp::Bin(self.take(1)?.to_vec())
            }
            0xd5 => {
                self.u8()?;
                Mp::Bin(self.take(2)?.to_vec())
            }
            0xd6 => {
                self.u8()?;
                Mp::Bin(self.take(4)?.to_vec())
            }
            0xd7 => {
                self.u8()?;
                Mp::Bin(self.take(8)?.to_vec())
            }
            0xd8 => {
                self.u8()?;
                Mp::Bin(self.take(16)?.to_vec())
            }
            0xd9 => {
                let n = self.u8()? as usize;
                Mp::Str(String::from_utf8_lossy(self.take(n)?).to_string())
            }
            0xda => {
                let n = self.be(2)? as usize;
                Mp::Str(String::from_utf8_lossy(self.take(n)?).to_string())
            }
            0xdb => {
                let n = self.be(4)? as usize;
                Mp::Str(String::from_utf8_lossy(self.take(n)?).to_string())
            }
            0xdc => {
                let n = self.be(2)? as usize;
                let mut items = Vec::with_capacity(n.min(4096));
                for _ in 0..n {
                    items.push(self.value(depth + 1)?);
                }
                Mp::Arr(items)
            }
            0xdd => {
                let n = self.be(4)? as usize;
                let mut items = Vec::with_capacity(n.min(4096));
                for _ in 0..n {
                    items.push(self.value(depth + 1)?);
                }
                Mp::Arr(items)
            }
            0xde => {
                let n = self.be(2)? as usize;
                let mut entries = Vec::with_capacity(n.min(4096));
                for _ in 0..n {
                    let k = self.value(depth + 1)?;
                    let v = self.value(depth + 1)?;
                    entries.push((k, v));
                }
                Mp::Map(entries)
            }
            0xdf => {
                let n = self.be(4)? as usize;
                let mut entries = Vec::with_capacity(n.min(4096));
                for _ in 0..n {
                    let k = self.value(depth + 1)?;
                    let v = self.value(depth + 1)?;
                    entries.push((k, v));
                }
                Mp::Map(entries)
            }
            _ => return None,
        })
    }
}

pub fn decode(buf: &[u8]) -> Option<Mp> {
    decode_with_pos(buf).0
}

/// 返回 (结果, 读完的位置)；失败时位置指向出错附近，便于定位。
pub fn decode_with_pos(buf: &[u8]) -> (Option<Mp>, usize) {
    let mut reader = Reader { buf, pos: 0 };
    let value = reader.value(0);
    (value, reader.pos)
}