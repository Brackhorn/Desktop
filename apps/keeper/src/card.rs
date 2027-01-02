//! The graphics card: which screens it has, what draws each one, and lending them. The kernel lets whoever borrows a screen change only what they were lent,
//! and when they're gone, however they went, it's free again.

use std::{collections::BTreeMap, fs, io, os::fd::{AsFd, BorrowedFd, OwnedFd}};

use drm::{ClientCapability, Device, control::{Device as Control, LeaseId, RawResourceHandle, connector, crtc, plane}};

pub struct Lent { pub fd: OwnedFd, who: LeaseId }

struct File(fs::File);
impl AsFd for File { fn as_fd(&self) -> BorrowedFd<'_> { self.0.as_fd() } }
impl Device for File {}
impl Control for File {}

pub struct Card { file: File, pub path: String, shares: BTreeMap<String, Vec<RawResourceHandle>> }

/// Gives each one of its choices, all of them different. (few of each: every way is tried, the first choices first)
fn each_their_own(choices: &[Vec<usize>]) -> Option<Vec<usize>> {
    fn go(c: &[Vec<usize>], had: &mut Vec<usize>) -> bool {
        let Some(mine) = c.get(had.len()) else { return true };
        for m in mine { if !had.contains(m) { had.push(*m); if go(c, had) { return true } had.pop(); } }
        false
    }
    let mut had = Vec::new();
    go(choices, &mut had).then_some(had)
}

fn cards() -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir("/dev/dri").into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|n| n.starts_with("card")).collect();
    v.sort();
    v.into_iter().map(|n| format!("/dev/dri/{n}")).collect()
}

impl Card {
    /// The card all of these screens are on.
    pub fn open(screens: &[String]) -> Result<Card, String> {
        let mut why = "there's no graphics card".to_string();
        for path in cards() {
            let file = match fs::OpenOptions::new().read(true).write(true).open(&path) { Ok(f) => File(f), Err(e) => { why = format!("{path}: {e}"); continue } };
            let mut c = Card { file, path, shares: BTreeMap::new() };
            if !screens.iter().all(|s| c.screens().iter().any(|x| x["name"] == **s)) { why = format!("{} doesn't have every one of these screens: {}", c.path, screens.join(", ")); continue }
            // (somebody else may have it: then nothing of this can be)
            if let Err(e) = c.file.acquire_master_lock() { why = format!("{} is somebody else's: {e}", c.path); continue }
            c.file.set_client_capability(ClientCapability::UniversalPlanes, true).map_err(|e| format!("{}: {e}", c.path))?;
            c.share_out(screens)?;
            return Ok(c)
        }
        Err(why)
    }
    pub fn is(&self, path: &str) -> bool { path == self.path }

    /// Every plug, and whether there's a screen in it.
    pub fn screens(&self) -> Vec<serde_json::Value> {
        let all = self.file.resource_handles().map(|r| r.connectors().to_vec()).unwrap_or_default();
        all.into_iter().filter_map(|h| self.file.get_connector(h, false).ok()).map(|c| serde_json::json!({ "name": c.to_string(), "there": c.state() == connector::State::Connected })).collect()
    }

    fn kind(&self, p: plane::Handle) -> u64 {
        let Ok(all) = self.file.get_properties(p) else { return 0 };
        let (ids, values) = all.as_props_and_values();
        ids.iter().zip(values).find(|(i, _)| self.file.get_property(**i).is_ok_and(|x| x.name().to_bytes() == b"type")).map_or(0, |x| *x.1)
    }

    /// Who gets what draws: one engine for each screen, and with it a layer for the picture and one for the pointer.
    pub fn share_out(&mut self, screens: &[String]) -> Result<(), String> {
        let bad = |e: io::Error| format!("{}: {e}", self.path);
        let res = self.file.resource_handles().map_err(bad)?;
        let crtcs: Vec<crtc::Handle> = res.crtcs().to_vec();
        let place = |h: &crtc::Handle| crtcs.iter().position(|c| c == h);
        let (mut plugs, mut choices) = (Vec::new(), Vec::new());
        for s in screens {
            let c = res.connectors().iter().filter_map(|h| self.file.get_connector(*h, false).ok()).find(|c| c.to_string() == *s).ok_or_else(|| format!("there's no {s}"))?;
            // (the one that shows something on it already comes first: no flicker)
            let now = c.current_encoder().and_then(|e| self.file.get_encoder(e).ok()).and_then(|e| e.crtc()).and_then(|h| place(&h));
            let mut can: Vec<usize> = now.into_iter().collect();
            for e in c.encoders().iter().filter_map(|e| self.file.get_encoder(*e).ok()) { for i in res.filter_crtcs(e.possible_crtcs()).iter().filter_map(place) { if !can.contains(&i) { can.push(i); } } }
            plugs.push(c.handle());
            choices.push(can);
        }
        let engines = each_their_own(&choices).ok_or_else(|| format!("{} can't show something else on each of these screens at once: {}", self.path, screens.join(", ")))?;
        let planes: Vec<(plane::Handle, u64, Vec<usize>)> = self.file.plane_handles().map_err(bad)?.into_iter().filter_map(|p| { let i = self.file.get_plane(p).ok()?; Some((p, self.kind(p), res.filter_crtcs(i.possible_crtcs()).iter().filter_map(place).collect())) }).collect();
        let mut shares: BTreeMap<String, Vec<RawResourceHandle>> = screens.iter().zip(plugs.iter().zip(&engines)).map(|(s, (p, e))| (s.clone(), vec![(*p).into(), crtcs[*e].into()])).collect();
        // (1 the picture's own layer, 2 the pointer's, 0 one over it: everybody needs the first, and the rest is as far as it goes round)
        for kind in [1, 2, 0] {
            let of: Vec<&(plane::Handle, u64, Vec<usize>)> = planes.iter().filter(|p| p.1 == kind).collect();
            let can: Vec<Vec<usize>> = engines.iter().map(|e| { let mut v: Vec<usize> = (0..of.len()).filter(|i| of[*i].2.contains(e)).collect(); v.sort_by_key(|i| of[*i].2.len()); v }).collect();
            match each_their_own(&can) {
                Some(got) => for (s, i) in screens.iter().zip(got) { if let Some(x) = shares.get_mut(s) { x.push(of[i].0.into()); } },
                None if kind == 1 => return Err(format!("{} has no layer of its own for each of these screens", self.path)),
                None => {}
            }
        }
        self.shares = shares;
        Ok(())
    }

    pub fn lend(&self, screen: &str) -> io::Result<Lent> {
        let share = self.shares.get(screen).ok_or(io::ErrorKind::NotFound)?;
        let (who, fd) = self.file.create_lease(share, (libc::O_CLOEXEC | libc::O_NONBLOCK) as u32)?;
        Ok(Lent { fd, who })
    }
    pub fn take_back(&self, l: Lent) { let _ = self.file.revoke_lease(l.who); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everybody_gets_their_own_when_there_is_a_way() {
        assert_eq!(each_their_own(&[vec![0, 1], vec![0]]), Some(vec![1, 0]));
        assert_eq!(each_their_own(&[vec![0, 1, 2], vec![0, 1], vec![1]]), Some(vec![2, 0, 1]));
        assert_eq!(each_their_own(&[vec![0], vec![0]]), None);
        assert_eq!(each_their_own(&[vec![], vec![0]]), None);
    }
}
