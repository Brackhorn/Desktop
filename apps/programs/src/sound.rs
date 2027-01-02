//! Sound out, and the microphone only when it's allowed. Every program gets a line of its own to the sound server that hands on everything but
//! asking to record (and telling the server itself what to do), so the switch in Settings holds whatever the program tries. The line speaks
//! PulseAudio's own protocol: a head of five numbers, then a command's words.

use std::{collections::VecDeque, fs, io, os::{fd::{AsRawFd, FromRawFd, OwnedFd, RawFd}, unix::net::{UnixListener, UnixStream}}, path::{Path, PathBuf}, sync::Arc};

const RECORD: u32 = 5;
/// Ending the server, throwing others out, and putting parts in or out of it.
const NEVER: [u32; 4] = [7, 48, 51, 52];
const COMMAND: u32 = u32::MAX;

pub type Asks = Arc<dyn Fn() -> bool + Send + Sync>;

/// The sound server's own place.
pub fn server() -> Option<PathBuf> {
    let said = std::env::var("PULSE_SERVER").ok().and_then(|s| s.strip_prefix("unix:").map(PathBuf::from));
    said.or_else(|| Some(crate::boxed::run_dir().join("pulse/native"))).filter(|p| p.exists())
}

/// Opens the line at `at`. `may` is asked each time the program wants to record.
pub fn open(at: &Path, server: PathBuf, may: Asks) -> io::Result<()> {
    if let Some(d) = at.parent() { fs::create_dir_all(d)?; }
    let _ = fs::remove_file(at);
    let door = UnixListener::bind(at)?;
    std::thread::Builder::new().name("sound".into()).spawn(move || for c in door.incoming().flatten() {
        let (server, may) = (server.clone(), may.clone());
        let _ = std::thread::Builder::new().name("sound".into()).spawn(move || { let _ = one(c, &server, may); });
    })?;
    Ok(())
}

fn one(program: UnixStream, server: &Path, may: Asks) -> io::Result<()> {
    let server = UnixStream::connect(server)?;
    let (p, s) = (Arc::new(program), Arc::new(server));
    let (p2, s2) = (p.clone(), s.clone());
    // (answers to the program come from both threads: a whole piece at a time)
    let talk = Arc::new(std::sync::Mutex::new(()));
    let talk2 = talk.clone();
    let back = std::thread::spawn(move || { let _ = carry(&s2, &p2, |_| None, &talk2, false); hang_up(&p2); hang_up(&s2); });
    let done = carry(&p, &s, |f| refuse(f, &may), &talk, true);
    hang_up(&p);
    hang_up(&s);
    let _ = back.join();
    done
}

fn hang_up(s: &UnixStream) { let _ = s.shutdown(std::net::Shutdown::Both); }

fn word(b: &[u8], at: usize) -> Option<u32> { Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?)) }

/// A piece that isn't handed on: what's answered instead.
fn refuse(f: &[u8], may: &Asks) -> Option<Vec<u8>> {
    if word(f, 4)? != COMMAND || *f.get(20)? != b'L' || *f.get(25)? != b'L' { return None }
    let (what, number) = (word(f, 21)?, word(f, 26)?);
    if !(NEVER.contains(&what) || what == RECORD && !may()) { return None }
    // An error, with the same number, that says "not allowed" (1).
    let mut a = Vec::new();
    for n in [15, COMMAND, 0, 0, 0] { a.extend_from_slice(&n.to_be_bytes()); }
    for n in [0u32, number, 1] { a.push(b'L'); a.extend_from_slice(&n.to_be_bytes()); }
    Some(a)
}

/// Hands pieces on, one whole piece at a time, with the open files that came along.
fn carry(from: &UnixStream, to: &UnixStream, no: impl Fn(&[u8]) -> Option<Vec<u8>>, talk: &std::sync::Mutex<()>, out: bool) -> io::Result<()> {
    let (mut held, mut files): (Vec<u8>, VecDeque<(usize, OwnedFd)>) = (Vec::new(), VecDeque::new());
    let mut first = out;
    loop {
        let (b, new) = hear(from)?;
        if b.is_empty() { return Ok(()) }
        files.extend(new.into_iter().map(|f| (held.len(), f)));
        held.extend_from_slice(&b);
        let mut at = 0;
        while let Some(len) = word(&held, at).map(|l| l as usize + 20) {
            if len > 64 << 20 { return Err(io::ErrorKind::InvalidData.into()) }
            if held.len() < at + len { break }
            let piece = &held[at..at + len];
            at += len;
            let mut with = Vec::new();
            while files.front().is_some_and(|f| f.0 < at) { with.extend(files.pop_front().map(|f| f.1)); }
            match no(piece) {
                Some(answer) => { let _one = talk.lock(); tell(from, &answer, &[], false)?; }
                // (who's asking is looked at once, with the first piece)
                None => { let _one = (!out).then(|| talk.lock()); tell(to, piece, &with, first)?; first = false; }
            }
        }
        held.drain(..at);
        for f in &mut files { f.0 -= at.min(f.0); }
    }
}

fn hear(s: &UnixStream) -> io::Result<(Vec<u8>, Vec<OwnedFd>)> {
    let mut b = vec![0u8; 65536];
    let mut more = [0u64; 64];
    let mut io_ = libc::iovec { iov_base: b.as_mut_ptr().cast(), iov_len: b.len() };
    // SAFETY: every pointer is to something that lives until the call is over, with its true length.
    unsafe {
        let mut m: libc::msghdr = std::mem::zeroed();
        (m.msg_iov, m.msg_iovlen, m.msg_control, m.msg_controllen) = (&mut io_, 1, more.as_mut_ptr().cast(), size_of_val(&more) as _);
        let n = loop { let n = libc::recvmsg(s.as_raw_fd(), &mut m, libc::MSG_CMSG_CLOEXEC); if n >= 0 { break n } let e = io::Error::last_os_error(); if e.kind() != io::ErrorKind::Interrupted { return Err(e) } };
        let mut files = Vec::new();
        let mut c = libc::CMSG_FIRSTHDR(&m);
        while !c.is_null() {
            if (*c).cmsg_level == libc::SOL_SOCKET && (*c).cmsg_type == libc::SCM_RIGHTS {
                let many = ((*c).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / size_of::<RawFd>();
                for i in 0..many { files.push(OwnedFd::from_raw_fd(libc::CMSG_DATA(c).cast::<RawFd>().add(i).read_unaligned())); }
            }
            c = libc::CMSG_NXTHDR(&m, c);
        }
        b.truncate(n as usize);
        Ok((b, files))
    }
}

fn tell(s: &UnixStream, mut b: &[u8], files: &[OwnedFd], who: bool) -> io::Result<()> {
    let mut files = &files[..files.len().min(16)];
    let mut who = who;
    while !b.is_empty() {
        let mut more = [0u64; 32];
        let mut io_ = libc::iovec { iov_base: b.as_ptr() as *mut _, iov_len: b.len() };
        // SAFETY: as above; the room for what goes along is bigger than 16 files and who we are.
        let n = unsafe {
            let mut m: libc::msghdr = std::mem::zeroed();
            (m.msg_iov, m.msg_iovlen) = (&mut io_, 1);
            let (rights, me) = (std::mem::size_of_val(files) as u32, size_of::<libc::ucred>() as u32);
            let len = if files.is_empty() { 0 } else { libc::CMSG_SPACE(rights) } + if who { libc::CMSG_SPACE(me) } else { 0 };
            if len > 0 {
                (m.msg_control, m.msg_controllen) = (more.as_mut_ptr().cast(), len as _);
                let mut c = libc::CMSG_FIRSTHDR(&m);
                if !files.is_empty() {
                    ((*c).cmsg_level, (*c).cmsg_type, (*c).cmsg_len) = (libc::SOL_SOCKET, libc::SCM_RIGHTS, libc::CMSG_LEN(rights) as _);
                    for (i, f) in files.iter().enumerate() { libc::CMSG_DATA(c).cast::<RawFd>().add(i).write_unaligned(f.as_raw_fd()); }
                    c = libc::CMSG_NXTHDR(&m, c);
                }
                if who {
                    ((*c).cmsg_level, (*c).cmsg_type, (*c).cmsg_len) = (libc::SOL_SOCKET, libc::SCM_CREDENTIALS, libc::CMSG_LEN(me) as _);
                    libc::CMSG_DATA(c).cast::<libc::ucred>().write_unaligned(libc::ucred { pid: libc::getpid(), uid: libc::getuid(), gid: libc::getgid() });
                }
            }
            libc::sendmsg(s.as_raw_fd(), &m, libc::MSG_NOSIGNAL)
        };
        if n < 0 { let e = io::Error::last_os_error(); if e.kind() == io::ErrorKind::Interrupted { continue } return Err(e) }
        b = &b[n as usize..];
        (files, who) = (&[], false);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::{Read, Write}, sync::atomic::{AtomicBool, Ordering}};

    fn piece(what: u32, number: u32, more: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        for n in [10 + more.len() as u32, COMMAND, 0, 0, 0] { b.extend_from_slice(&n.to_be_bytes()); }
        for n in [what, number] { b.push(b'L'); b.extend_from_slice(&n.to_be_bytes()); }
        b.extend_from_slice(more);
        b
    }

    #[test]
    fn everything_goes_on_but_recording_without_leave() {
        let d = std::env::temp_dir().join(format!("brackhorn-sound-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let server = UnixListener::bind(d.join("server")).unwrap();
        let may = Arc::new(AtomicBool::new(false));
        let m = may.clone();
        open(&d.join("line"), d.join("server"), Arc::new(move || m.load(Ordering::SeqCst))).unwrap();
        let mut p = UnixStream::connect(d.join("line")).unwrap();
        let (mut s, _) = server.accept().unwrap();
        for x in [&p, &s] { x.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap(); }
        // Two pieces in three lots, the second one is asking to record; then one more that's only asking how it is.
        let (play, rec, ask) = (piece(3, 1, b"music"), piece(RECORD, 2, b"mic"), piece(20, 3, b""));
        let all = [play.clone(), rec.clone(), ask.clone()].concat();
        for part in [&all[..7], &all[7..40], &all[40..]] { p.write_all(part).unwrap(); std::thread::sleep(std::time::Duration::from_millis(30)); }
        let mut got = vec![0; play.len() + ask.len()];
        s.read_exact(&mut got).unwrap();
        assert_eq!(got, [play, ask].concat());
        let mut no = vec![0; 35];
        p.read_exact(&mut no).unwrap();
        assert_eq!((word(&no, 0), word(&no, 21), word(&no, 26), word(&no, 31)), (Some(15), Some(0), Some(2), Some(1)));
        may.store(true, Ordering::SeqCst);
        p.write_all(&rec).unwrap();
        let mut got = vec![0; rec.len()];
        s.read_exact(&mut got).unwrap();
        assert_eq!(got, rec);
        // And back.
        s.write_all(&piece(2, 2, b"yes")).unwrap();
        let mut got = vec![0; 33];
        p.read_exact(&mut got).unwrap();
        assert_eq!(got, piece(2, 2, b"yes"));
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn open_files_go_along_with_their_piece() {
        let (a, b) = UnixStream::pair().unwrap();
        let f: OwnedFd = fs::File::open("/etc/passwd").unwrap().into();
        tell(&a, b"hello", &[f], true).unwrap();
        let (t, files) = hear(&b).unwrap();
        assert_eq!((t.as_slice(), files.len()), (&b"hello"[..], 1));
    }
}
