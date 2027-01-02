//! What a desktop says and hears: seatd's own way (libseat), two small numbers and then what belongs to them.

use std::{io, os::{fd::{AsRawFd, RawFd}, unix::net::UnixStream}};

#[derive(Debug, PartialEq)]
pub enum Ask { Open, Close, OpenThing(String), CloseThing(i32), Disabled, Ping, Other }
#[derive(Debug, PartialEq)]
pub enum Tell { Opened, Closed, OpenedThing(i32), ClosedThing, Enable, Pong, Disabled, No(i32) }

/// The next whole thing that was said. None: there's more to come. Err: it isn't anything this could be.
pub fn take(b: &mut Vec<u8>) -> Result<Option<Ask>, ()> {
    if b.len() < 4 { return Ok(None) }
    let (op, n) = (u16::from_le_bytes([b[0], b[1]]), u16::from_le_bytes([b[2], b[3]]) as usize);
    if n > 4096 { return Err(()) }
    if b.len() < 4 + n { return Ok(None) }
    let body: Vec<u8> = b.drain(..4 + n).skip(4).collect();
    let number = || body.get(..4).and_then(|b| b.try_into().ok()).map(i32::from_le_bytes).ok_or(());
    Ok(Some(match op {
        1 => Ask::Open,
        2 => Ask::Close,
        // (how long it is comes first, with the zero at its end)
        3 => Ask::OpenThing(String::from_utf8(body.get(2..).ok_or(())?.split(|c| *c == 0).next().unwrap_or_default().to_vec()).map_err(|_| ())?),
        4 => Ask::CloseThing(number()?),
        5 => Ask::Disabled,
        7 => Ask::Ping,
        _ => Ask::Other,
    }))
}

pub fn written(t: &Tell) -> Vec<u8> {
    let (op, body): (u16, Vec<u8>) = match t {
        Tell::Opened => (0x8001, [&6u16.to_le_bytes()[..], b"seat0\0"].concat()),
        Tell::Closed => (0x8002, vec![]),
        Tell::OpenedThing(n) => (0x8003, n.to_le_bytes().to_vec()),
        Tell::ClosedThing => (0x8004, vec![]),
        Tell::Enable => (0x8006, vec![]),
        Tell::Pong => (0x8007, vec![]),
        Tell::Disabled => (0x8009, vec![]),
        Tell::No(e) => (0xffff, e.to_le_bytes().to_vec()),
    };
    [&op.to_le_bytes()[..], &(body.len() as u16).to_le_bytes(), &body].concat()
}
/// Says it, with an open file when there's one to hand over.
pub fn tell(s: &UnixStream, t: Tell, fd: Option<RawFd>) -> io::Result<()> {
    let mut b = written(&t);
    let mut iov = libc::iovec { iov_base: b.as_mut_ptr().cast(), iov_len: b.len() };
    let mut room = [0u64; 4];
    let mut m: libc::msghdr = unsafe { std::mem::zeroed() };
    (m.msg_iov, m.msg_iovlen) = (&mut iov, 1);
    if let Some(fd) = fd {
        unsafe {
            (m.msg_control, m.msg_controllen) = (room.as_mut_ptr().cast(), libc::CMSG_SPACE(4) as usize);
            let c = libc::CMSG_FIRSTHDR(&m);
            ((*c).cmsg_level, (*c).cmsg_type, (*c).cmsg_len) = (libc::SOL_SOCKET, libc::SCM_RIGHTS, libc::CMSG_LEN(4) as usize);
            libc::CMSG_DATA(c).cast::<RawFd>().write_unaligned(fd);
        }
    }
    let n = unsafe { libc::sendmsg(s.as_raw_fd(), &m, libc::MSG_NOSIGNAL) };
    if n == b.len() as isize { Ok(()) } else if n < 0 { Err(io::Error::last_os_error()) } else { Err(io::ErrorKind::WriteZero.into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_desktop_says_is_read_also_in_pieces() {
        let whole = [&[1u8, 0, 0, 0][..], &[3, 0, 17, 0, 15, 0], b"/dev/dri/card0\0", &[4, 0, 4, 0, 2, 0, 0, 0], &[6, 0, 4, 0, 2, 0, 0, 0]].concat();
        let (mut b, mut got) = (Vec::new(), Vec::new());
        for c in whole { b.push(c); while let Ok(Some(a)) = take(&mut b) { got.push(a); } }
        assert_eq!(got, [Ask::Open, Ask::OpenThing("/dev/dri/card0".into()), Ask::CloseThing(2), Ask::Other]);
        assert!(b.is_empty());
        assert_eq!(take(&mut vec![4, 0, 1, 0, 9]), Err(()));
        assert_eq!(take(&mut vec![3, 0, 255, 255]), Err(()));
    }
    #[test]
    fn what_it_hears_is_as_libseat_reads_it() {
        assert_eq!(written(&Tell::Opened), [&[1, 0x80, 8, 0, 6, 0][..], b"seat0\0"].concat());
        assert_eq!(written(&Tell::No(13)), [0xff, 0xff, 4, 0, 13, 0, 0, 0]);
    }
}
