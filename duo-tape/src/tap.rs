// SIMH .tap files on Linux: the tape library's storage format, the same one the drive writes to the card.
// record = len32le, data, pad to even, len32le; tape mark = 0; end of medium = 0xFFFFFFFF.
use crate::{Drive, EOM, ERR, MAXREC, TM};
use std::io::{Read, Write};

pub enum Item { Rec(Vec<u8>), Mark }

pub fn parse(path: &str) -> Result<Vec<Item>, String> {
    let mut b = vec![]; std::fs::File::open(path).map_err(|e| e.to_string())?.read_to_end(&mut b).map_err(|e| e.to_string())?;
    parse_bytes(&b)
}

pub fn parse_bytes(b: &[u8]) -> Result<Vec<Item>, String> {
    let b = b.to_vec();
    let (mut i, mut out) = (0usize, vec![]);
    let u32at = |b: &[u8], i: usize| -> Option<u32> { b.get(i..i + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]])) };
    while i + 4 <= b.len() {
        let l = u32at(&b, i).unwrap();
        if l == 0xFFFF_FFFF { break; }
        if l == 0 { out.push(Item::Mark); i += 4; continue; }
        let n = (l & 0x00FF_FFFF) as usize; let pad = n & 1;
        let data = b.get(i + 4..i + 4 + n).ok_or("truncated record")?.to_vec();
        if u32at(&b, i + 4 + n + pad) != Some(l) { return Err(format!("bad trailing length at byte {i}")); }
        out.push(Item::Rec(data)); i += 8 + n + pad;
    }
    Ok(out)
}

pub fn write_items(path: &str, items: &[Item]) -> std::io::Result<()> {
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    for it in items {
        match it {
            Item::Mark => f.write_all(&0u32.to_le_bytes())?,
            Item::Rec(d) => {
                let l = (d.len() as u32).to_le_bytes();
                f.write_all(&l)?; f.write_all(d)?; if d.len() & 1 == 1 { f.write_all(&[0])?; } f.write_all(&l)?;
            }
        }
    }
    f.write_all(&0xFFFF_FFFFu32.to_le_bytes())?; f.flush()
}

pub struct Info { pub files: usize, pub records: usize, pub bytes: u64, pub tape_bytes: u64 }
impl Info {
    pub fn from(items: &[Item]) -> Info {
        let mut i = Info { files: 0, records: 0, bytes: 0, tape_bytes: 4 };
        let mut open = false;
        for it in items {
            match it {
                Item::Mark => { if open { i.files += 1; } open = false; i.tape_bytes += 4; }
                Item::Rec(d) => { open = true; i.records += 1; i.bytes += d.len() as u64; i.tape_bytes += 8 + d.len() as u64 + (d.len() as u64 & 1); }
            }
        }
        if open { i.files += 1; }
        i
    }
    pub fn of(path: &str) -> Result<Info, String> { parse(path).map(|v| Info::from(&v)) }
    pub fn line(&self) -> String { format!("{} files, {} records, {} bytes", self.files, self.records, self.bytes) }
}

/// mktap OUT.tap FILE... [--rec N]: each FILE becomes one tape file (records + tape mark).
pub fn mktap_cmd(args: &[String]) {
    let mut rec = 4096usize; let mut files = vec![]; let mut out = None; let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--rec" { rec = it.next().and_then(|s| s.parse().ok()).unwrap_or(4096).clamp(1, MAXREC); }
        else if out.is_none() { out = Some(a.clone()); } else { files.push(a.clone()); }
    }
    let out = out.expect("mktap OUT.tap FILE... [--rec N]");
    let mut items = vec![];
    for f in &files {
        let mut d = vec![]; std::fs::File::open(f).expect("open").read_to_end(&mut d).unwrap();
        for c in d.chunks(rec) { items.push(Item::Rec(c.to_vec())); }
        items.push(Item::Mark);
    }
    write_items(&out, &items).expect("write");
    println!("{out}: {}", Info::from(&items).line());
}

/// Copy a .tap file onto the drive: format, then write every record and tape mark.
pub fn mount(d: &Drive, path: &str, progress: &mut dyn FnMut(usize, usize)) -> Result<usize, String> {
    let items = parse(path)?;
    if let Some(Item::Rec(r)) = items.iter().find(|x| matches!(x, Item::Rec(r) if r.len() > MAXREC)) { return Err(format!("record of {} bytes is over the drive's {MAXREC}", r.len())); }
    let (f, v) = d.op(2, 0x5AFE); if f & ERR != 0 { return Err(format!("format failed (code {v})")); }
    let total = items.len();
    for (k, it) in items.iter().enumerate() {
        let (f, v) = match it { Item::Mark => d.op(6, 0), Item::Rec(r) => { d.put(r); d.op(4, r.len() as u32) } };
        if f & ERR != 0 { return Err(format!("drive error at item {k} (code {v})")); }
        progress(k + 1, total);
    }
    Ok(total)
}

/// Read the whole drive from load point into a .tap file.
pub fn export(d: &Drive, path: &str, progress: &mut dyn FnMut(usize)) -> Result<Info, String> {
    let (f, v) = d.op(1, 0); if f & ERR != 0 { return Err(format!("load failed (code {v})")); }
    let mut items = vec![];
    loop {
        let (f, v) = d.op(5, 0);
        if f & ERR != 0 { return Err(format!("read error (code {v})")); }
        if f & EOM != 0 { break; }
        if f & TM != 0 { items.push(Item::Mark); } else { items.push(Item::Rec(d.get(v as usize))); }
        progress(items.len());
    }
    write_items(path, &items).map_err(|e| e.to_string())?;
    Ok(Info::from(&items))
}
