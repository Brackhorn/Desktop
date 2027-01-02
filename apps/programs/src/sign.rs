//! Who signed a program, looked at the way Microsoft's "Windows Authenticode Portable Executable Signature Format" says: the file is counted anew
//! and has to be what was signed, the signature has to be the certificate's own, and the certificate has to lead to one this PC trusts. Without the
//! last, anybody could sign as "Microsoft".

use std::{io::Read, path::{Path, PathBuf}};

use sha2::{Digest, Sha256, Sha384, Sha512};

use crate::file::{Front, Source, front, u16_at, u32_at};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Signed {
    By(String),
    /// Whole and signed, but nobody this PC knows vouches for who did.
    Unknown(String),
    No,
}

// ---- DER -------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Part<'a> { tag: u8, body: &'a [u8], all: &'a [u8] }

fn next<'a>(d: &mut &'a [u8]) -> Option<Part<'a>> {
    let all = *d;
    let (tag, first) = (*all.first()?, *all.get(1)? as usize);
    let (from, len) = if first < 128 { (2, first) } else {
        let n = first & 127;
        if n == 0 || n > 4 { return None }
        (2 + n, all.get(2..2 + n)?.iter().fold(0usize, |v, b| v << 8 | *b as usize))
    };
    let to = from.checked_add(len)?;
    let body = all.get(from..to)?;
    *d = &all[to..];
    Some(Part { tag, body, all: &all[..to] })
}

fn parts(mut d: &[u8]) -> Vec<Part<'_>> { let mut v = Vec::new(); while let Some(p) = next(&mut d) { v.push(p); if v.len() > 4096 { break } } v }

/// The part inside that many parts, each by its number.
fn down<'a>(d: &'a [u8], way: &[usize]) -> Option<Part<'a>> {
    let p = *parts(d).get(*way.first()?)?;
    if way.len() == 1 { Some(p) } else { down(p.body, &way[1..]) }
}

const SHA1: &[u8] = &[0x2b, 14, 3, 2, 26];
const SHA2: &[u8] = &[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2];
const RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 13, 1, 1];
const WHOLE: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 13, 1, 9, 4];
const FOR_CODE: &[u8] = &[0x2b, 6, 1, 5, 5, 7, 3, 3];

// ---- hashes ----------------------------------------------------------------

struct Sha1 { h: [u32; 5], rest: Vec<u8>, len: u64 }

impl Sha1 {
    fn new() -> Sha1 { Sha1 { h: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0], rest: Vec::new(), len: 0 } }
    fn block(h: &mut [u32; 5], b: &[u8]) {
        let mut w = [0u32; 80];
        for (i, c) in b.chunks_exact(4).enumerate() { w[i] = u32::from_be_bytes([c[0], c[1], c[2], c[3]]); }
        for i in 16..80 { w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1); }
        let [mut a, mut b, mut c, mut d, mut e] = *h;
        for (i, w) in w.iter().enumerate() {
            let (f, k) = match i / 20 { 0 => (b & c | !b & d, 0x5a827999), 1 => (b ^ c ^ d, 0x6ed9eba1), 2 => (b & c | b & d | c & d, 0x8f1bbcdc), _ => (b ^ c ^ d, 0xca62c1d6u32) };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*w);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) { *x = x.wrapping_add(y); }
    }
    fn add(&mut self, b: &[u8]) {
        self.len += b.len() as u64;
        self.rest.extend_from_slice(b);
        let whole = self.rest.len() / 64 * 64;
        for c in self.rest[..whole].chunks_exact(64) { Self::block(&mut self.h, c); }
        self.rest.drain(..whole);
    }
    fn done(mut self) -> Vec<u8> {
        let bits = self.len * 8;
        self.rest.push(0x80);
        while self.rest.len() % 64 != 56 { self.rest.push(0); }
        self.rest.extend_from_slice(&bits.to_be_bytes());
        for c in self.rest.chunks_exact(64) { Self::block(&mut self.h, c); }
        self.h.iter().flat_map(|w| w.to_be_bytes()).collect()
    }
}

enum Sum { One(Sha1), Two(Sha256), Three(Sha384), Five(Sha512) }

impl Sum {
    /// By the number Microsoft and everybody else gives each.
    fn of(oid: &[u8]) -> Option<Sum> {
        if oid == SHA1 { return Some(Sum::One(Sha1::new())) }
        match oid.strip_prefix(SHA2)? { [1] => Some(Sum::Two(Sha256::new())), [2] => Some(Sum::Three(Sha384::new())), [3] => Some(Sum::Five(Sha512::new())), _ => None }
    }
    fn add(&mut self, b: &[u8]) { match self { Sum::One(s) => s.add(b), Sum::Two(s) => s.update(b), Sum::Three(s) => s.update(b), Sum::Five(s) => s.update(b) } }
    fn done(self) -> Vec<u8> { match self { Sum::One(s) => s.done(), Sum::Two(s) => s.finalize().to_vec(), Sum::Three(s) => s.finalize().to_vec(), Sum::Five(s) => s.finalize().to_vec() } }
}

fn sum(oid: &[u8], b: &[u8]) -> Option<Vec<u8>> { let mut s = Sum::of(oid)?; s.add(b); Some(s.done()) }

// ---- RSA -------------------------------------------------------------------

/// A number as words, the smallest first.
fn number(b: &[u8]) -> Vec<u64> { b.rchunks(8).map(|c| c.iter().fold(0, |v, b| v << 8 | *b as u64)).collect() }

/// a × b, and what's left after taking n away as often as it goes.
fn times(a: &[u64], b: &[u64], n: &[u64]) -> Vec<u64> {
    let less = |r: &[u64]| r.iter().rev().cmp(n.iter().rev()).is_lt();
    let take = |r: &mut [u64]| { let mut low = false; for (x, y) in r.iter_mut().zip(n) { let (v, p) = x.overflowing_sub(*y); let (v, q) = v.overflowing_sub(low as u64); *x = v; low = p | q; } };
    let mut r = vec![0u64; n.len()];
    for i in (0..b.len() * 64).rev() {
        let mut up = 0;
        for x in r.iter_mut() { let u = *x >> 63; *x = *x << 1 | up; up = u; }
        if up == 1 || !less(&r) { take(&mut r); }
        if b[i / 64] >> (i % 64) & 1 == 1 {
            let mut up = false;
            for (x, y) in r.iter_mut().zip(a) { let (v, p) = x.overflowing_add(*y); let (v, q) = v.overflowing_add(up as u64); *x = v; up = p | q; }
            if up || !less(&r) { take(&mut r); }
        }
    }
    r
}

/// Whether `signature` is `key`'s own over what adds up to `sum` (RSASSA-PKCS1-v1_5, RFC 8017).
fn checks(key: (&[u8], &[u8]), oid: &[u8], sum: &[u8], signature: &[u8]) -> bool {
    let n = key.0.iter().position(|b| *b != 0).map_or(&[][..], |i| &key.0[i..]);
    let e = key.1.iter().take(5).fold(0u64, |v, b| v << 8 | *b as u64);
    if !(128..=1024).contains(&n.len()) || n.last().is_none_or(|b| b & 1 == 0) || e < 3 || key.1.len() > 5 || signature.len() > n.len() + 8 { return false }
    let m = number(n);
    let mut s = number(signature);
    s.resize(m.len().max(s.len()), 0);
    if s.len() != m.len() || !s.iter().rev().cmp(m.iter().rev()).is_lt() { return false }
    let mut r = s.clone();
    for i in (0..63 - e.leading_zeros()).rev() { r = times(&r, &r, &m); if e >> i & 1 == 1 { r = times(&s, &r, &m); } }
    let got: Vec<u8> = r.iter().rev().flat_map(|w| w.to_be_bytes()).skip(m.len() * 8 - n.len()).collect();
    let alg = |null: bool| { let mut a = vec![6, oid.len() as u8]; a.extend_from_slice(oid); if null { a.extend_from_slice(&[5, 0]); } a };
    [true, false].into_iter().any(|null| {
        let a = alg(null);
        let mut info = vec![0x30, (a.len() + sum.len() + 4) as u8, 0x30, a.len() as u8];
        info.extend_from_slice(&a);
        info.extend_from_slice(&[4, sum.len() as u8]);
        info.extend_from_slice(sum);
        let Some(pad) = n.len().checked_sub(info.len() + 3).filter(|p| *p >= 8) else { return false };
        let mut want = vec![0, 1];
        want.resize(2 + pad, 0xff);
        want.push(0);
        want.extend_from_slice(&info);
        want == got
    })
}

// ---- certificates ----------------------------------------------------------

struct Cert<'a> { all: &'a [u8], tbs: &'a [u8], number: &'a [u8], issuer: &'a [u8], subject: Part<'a>, key: (&'a [u8], &'a [u8]), how: &'a [u8], signature: &'a [u8], can_vouch: bool, for_code: bool }

fn cert(all: &[u8]) -> Option<Cert<'_>> {
    let top = down(all, &[0])?;
    let (tbs, how, signature) = (down(top.body, &[0])?, down(top.body, &[1, 0])?.body, down(top.body, &[2])?.body.get(1..)?);
    let p = parts(tbs.body);
    let o = usize::from(p.first()?.tag == 0xa0);
    let info = parts(p.get(o + 5)?.body);
    if !down(info.first()?.body, &[0])?.body.starts_with(RSA) { return None }
    let key = down(info.get(1)?.body.get(1..)?, &[0])?;
    let (mut can_vouch, mut for_code) = (false, false);
    for e in p.iter().skip(o + 6).filter(|x| x.tag == 0xa3).flat_map(|x| down(x.body, &[0]).map(|l| parts(l.body)).unwrap_or_default()) {
        let f = parts(e.body);
        let (Some(id), Some(v)) = (f.first(), f.last()) else { continue };
        match id.body {
            [0x55, 0x1d, 19] => can_vouch = down(v.body, &[0, 0]).is_some_and(|b| b.tag == 1 && b.body == [0xff]),
            [0x55, 0x1d, 37] => for_code = down(v.body, &[0]).is_some_and(|l| parts(l.body).iter().any(|u| u.body == FOR_CODE)),
            _ => {}
        }
    }
    Some(Cert { all: top.all, tbs: tbs.all, number: p.get(o)?.body, issuer: p.get(o + 2)?.all, subject: *p.get(o + 4)?, key: (down(key.body, &[0])?.body, down(key.body, &[1])?.body), how, signature, can_vouch, for_code })
}

impl Cert<'_> {
    /// Its name: the one people know it by, or else the company's.
    fn name(&self) -> String {
        let all = parts(self.subject.body);
        let get = |k: u8| all.iter().filter_map(|s| { let f = parts(down(s.body, &[0])?.body); (f.len() > 1 && f[0].body == [0x55, 4, k]).then(|| f[1]) }).next().map(|t| match t.tag {
            0x1e => String::from_utf16_lossy(&t.body.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()),
            _ => String::from_utf8_lossy(t.body).into_owned(),
        });
        get(3).or_else(|| get(10)).unwrap_or_default().trim().chars().filter(|c| !c.is_control()).take(80).collect()
    }
    fn by(&self, other: &Cert) -> bool {
        let oid = match self.how.strip_prefix(RSA) { Some([5]) => SHA1.to_vec(), Some([11]) => [SHA2, &[1]].concat(), Some([12]) => [SHA2, &[2]].concat(), Some([13]) => [SHA2, &[3]].concat(), _ => return false };
        self.issuer == other.subject.all && sum(&oid, self.tbs).is_some_and(|s| checks(other.key, &oid, &s, self.signature))
    }
}

/// The two that Microsoft signs its own programs under. Their root isn't among the ones browsers bring, so they're known by their fingerprint.
const MICROSOFT: [&str; 2] = ["f252e794fe438e35ace6e53762c0a234a2c52135", "8bfe3107712b3c886b1c96aaec89984914dc9b6b"];

/// The certificates this PC trusts.
fn roots() -> Vec<Vec<u8>> {
    let Some(text) = ["/etc/ssl/certs/ca-certificates.crt", "/etc/ssl/cert.pem", "/etc/pki/tls/certs/ca-bundle.crt"].iter().find_map(|f| std::fs::read_to_string(f).ok()) else { return Vec::new() };
    text.split("-----BEGIN CERTIFICATE-----").skip(1).filter_map(|p| base64(p.split("-----END").next()?)).collect()
}

fn base64(t: &str) -> Option<Vec<u8>> {
    let (mut out, mut v, mut n) = (Vec::new(), 0u32, 0);
    for c in t.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        let d = match c { b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52, b'+' => 62, b'/' => 63, _ => return None };
        v = v << 6 | d as u32;
        n += 6;
        if n >= 8 { n -= 8; out.push((v >> n) as u8); }
    }
    Some(out)
}

/// Whether it leads, one vouching for the next, to one this PC trusts.
fn trusted(who: &Cert, bag: &[Cert], roots: &[Cert]) -> bool {
    let known = |c: &Cert| roots.iter().any(|r| r.all == c.all) || sum(SHA1, c.all).is_some_and(|s| MICROSOFT.contains(&s.iter().map(|b| format!("{b:02x}")).collect::<String>().as_str()));
    if !who.for_code { return false }
    let mut at = who;
    for _ in 0..8 {
        if roots.iter().any(|r| at.by(r)) { return true }
        let Some(up) = bag.iter().find(|c| c.can_vouch && c.all != at.all && at.by(c)) else { return false };
        if known(up) { return true }
        at = up;
    }
    false
}

// ---- the signature ----------------------------------------------------------

/// What was signed: how it's counted and what it came to, and who did it, once all of that holds together.
fn open(p7: &[u8]) -> Option<(Vec<u8>, Vec<u8>, Signed)> {
    let data = parts(down(p7, &[0, 1, 0])?.body);
    let content = down(data.get(2)?.body, &[1, 0])?;
    let digest = parts(down(content.body, &[1])?.body);
    let (how, file) = (down(digest.first()?.body, &[0])?.body.to_vec(), digest.get(1)?.body.to_vec());
    let bag: Vec<Cert> = data.iter().filter(|p| p.tag == 0xa0).flat_map(|p| parts(p.body)).filter_map(|c| cert(c.all)).collect();
    let signer = parts(down(data.last()?.body, &[0])?.body);
    let (by, oid, said) = (parts(signer.get(1)?.body), down(signer.get(2)?.body, &[0])?.body, signer.get(3).filter(|a| a.tag == 0xa0)?);
    let whole = parts(said.body).into_iter().find_map(|a| { let f = parts(a.body); (f.first()?.body == WHOLE).then(|| down(f.get(1)?.body, &[0]).map(|d| d.body.to_vec()))? })?;
    if sum(oid, content.body)? != whole { return None }
    let who = bag.iter().find(|c| c.issuer == by.first().map_or(&[][..], |p| p.all) && by.get(1).is_some_and(|n| n.body == c.number))?;
    // (what's signed is the list as a set, which only its first byte says)
    let mut set = said.all.to_vec();
    set[0] = 0x31;
    if !checks(who.key, oid, &sum(oid, &set)?, signer.get(5)?.body) { return None }
    let roots = roots();
    let roots: Vec<Cert> = roots.iter().filter_map(|r| cert(r)).collect();
    let name = who.name();
    Some((how, file, if trusted(who, &bag, &roots) { Signed::By(name) } else { Signed::Unknown(name) }))
}

pub fn of(path: &Path) -> Signed {
    std::panic::catch_unwind(|| {
        let s = Source::open(path).ok()?;
        match front(&s) { Front::Pe(pe) => program(&s, &pe), Front::Msi => package(path), _ => None }
    }).ok().flatten().unwrap_or(Signed::No)
}

fn program(s: &Source, pe: &crate::file::Pe) -> Option<Signed> {
    let (at, len) = pe.signature;
    // (it's the last thing in the file: what came after it would be signed by nobody)
    if at == 0 || len < 16 || len > 64 << 20 || at <= pe.signed_at || at + len != s.len { return None }
    let b = s.read(at, len as usize)?;
    if u16_at(&b, 6)? != 2 { return None }
    let (how, want, who) = open(b.get(8..(u32_at(&b, 0)? as usize).min(b.len()))?)?;
    let mut h = Sum::of(&how)?;
    for (mut from, to) in [(0, pe.sum_at), (pe.sum_at + 4, pe.signed_at), (pe.signed_at + 8, at)] {
        while from < to { let c = s.read(from, (to - from).min(1 << 20) as usize)?; h.add(&c); from += c.len() as u64; }
    }
    (h.done() == want).then_some(who)
}

/// An .msi: everything in it but the signature, in the order of the names' own bytes, each folder's number after what's in it.
fn package(path: &Path) -> Option<Signed> {
    let mut c = cfb::open(path).ok()?;
    let mut b = Vec::new();
    c.open_stream("/\u{5}DigitalSignature").ok()?.take(64 << 20).read_to_end(&mut b).ok()?;
    if c.exists("/\u{5}MsiDigitalSignatureEx") { return None }
    let (how, want, who) = open(&b)?;
    let mut h = Sum::of(&how)?;
    fn folder(c: &mut cfb::CompoundFile<std::fs::File>, at: PathBuf, number: [u8; 16], h: &mut Sum, deep: usize) -> Option<()> {
        let mut all: Vec<(Vec<u8>, PathBuf, bool, [u8; 16])> = c.read_storage(&at).ok()?.filter(|e| deep > 0 || e.name() != "\u{5}DigitalSignature")
            .map(|e| (e.name().encode_utf16().flat_map(u16::to_le_bytes).collect(), e.path().to_path_buf(), e.is_stream(), e.clsid().to_bytes_le())).collect();
        all.sort();
        for (_, p, stream, number) in all {
            if !stream { if deep > 8 { return None } folder(c, p, number, h, deep + 1)?; continue }
            let mut s = c.open_stream(&p).ok()?;
            let mut b = vec![0; 1 << 20];
            loop { match s.read(&mut b).ok()? { 0 => break, n => h.add(&b[..n]) } }
        }
        h.add(&number);
        Some(())
    }
    let root = c.root_entry().clsid().to_bytes_le();
    folder(&mut c, "/".into(), root, &mut h, 0)?;
    (h.done() == want).then_some(who)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file::tests::made;

    fn hex(b: &[u8]) -> String { b.iter().map(|b| format!("{b:02x}")).collect() }

    #[test]
    fn sums_are_right() {
        assert_eq!(hex(&sum(SHA1, b"abc").unwrap()), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(&sum(SHA1, &[b'a'; 1000]).unwrap()), "291e9a6c66994949b57ba5e650361e98fc36b1ba");
        assert_eq!(hex(&sum(&[SHA2, &[1]].concat(), b"abc").unwrap()), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(base64("aGVs\nbG8="), Some(b"hello".to_vec()));
        // 7 × 13 = 91, and 91 - 5 × 17 = 6
        assert_eq!(times(&[7], &[13], &[17]), [6]);
    }

    #[test]
    fn signed_only_when_the_file_is_what_was_signed() {
        let Some(good) = made("Sketcher Setup 4.2.exe") else { return };
        // (the workflow puts the one who made these certificates among the ones this PC trusts)
        let trusted = std::env::var_os("BRACKHORN_TEST_TRUSTED").is_some();
        let want = |n: &str| if trusted { Signed::By(n.into()) } else { Signed::Unknown(n.into()) };
        assert_eq!(of(&good), want("Northfield Software"));
        assert_eq!(of(&made("Signed the old way.exe").unwrap()), want("Northfield Software"), "counted the way of 2010");
        assert_eq!(of(&made("Says it's Microsoft.exe").unwrap()), Signed::Unknown("Microsoft Corporation".into()), "nobody vouches for it");
        assert_eq!(of(&made("Sketcher.exe").unwrap()), Signed::No);
        assert_eq!(of(&made("Plant Designer.msi").unwrap()), want("Northfield Software"));
        let d = std::env::temp_dir().join(format!("brackhorn-sign-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let b = std::fs::read(&good).unwrap();
        for at in [0x50, 700, 5000] { let mut b = b.clone(); b[at] ^= 1; std::fs::write(d.join("x.exe"), &b).unwrap(); assert_eq!(of(&d.join("x.exe")), Signed::No, "one bit at {at} changed"); }
        let mut more = b.clone();
        more.extend_from_slice(b"something after it");
        std::fs::write(d.join("x.exe"), &more).unwrap();
        assert_eq!(of(&d.join("x.exe")), Signed::No);
        std::fs::remove_dir_all(d).unwrap();
    }
}
