//! Several people on one PC ("People at this PC" in Settings). This small program is the only one that opens the graphics card. It lends each person one
//! screen of it (a DRM lease) and hands them the keyboards, mice and controllers that are theirs. Each of them then runs their own desktop, as their own
//! account, which needs no change for it: this talks the way seatd does, and a desktop asks it for "the card" as it always does.
//!
//!   brackhorn-keeper [PEOPLE.json] [FOLDER]     /etc/brackhorn/people.json and /run/brackhorn/people when nothing is said
//!
//! In the folder each person has a door of their own, named after their account, which only they can open; `control` is for Settings and the sign-in.

mod card;
mod people;
mod things;
mod wire;

use std::{collections::BTreeMap, fs, io::{self, Read, Write}, os::{fd::{AsRawFd, OwnedFd, RawFd}, unix::{fs::{chown, PermissionsExt}, net::{UnixListener, UnixStream}}}, path::{Path, PathBuf}, time::{Duration, Instant}};

use serde_json::{Value, json};

use card::{Card, Lent};
use people::Person;
use things::Thing;
use wire::{Ask, Tell};

fn say(t: &str) { println!("{t}"); }

enum Given { Screen(Lent), Thing(OwnedFd, String) }

/// Somebody's place: what's theirs, and their desktop while it's there.
struct Place { who: Person, door: UnixListener, talk: Option<Talk> }
struct Talk { stream: UnixStream, heard: Vec<u8>, given: BTreeMap<i32, (String, Given)>, next: i32 }

/// Somebody at the other end of `control`. `waits`: for the first thing that's pressed, until then.
struct Asker { stream: UnixStream, heard: Vec<u8>, root: bool, waits: Option<(Instant, Vec<(OwnedFd, Thing)>)> }

struct Keeper { card: Card, file: PathBuf, folder: PathBuf, places: Vec<Place>, control: UnixListener, askers: Vec<Asker>, changed: bool }

fn door(path: &Path, mode: u32, owner: Option<u32>) -> io::Result<UnixListener> {
    let _ = fs::remove_file(path);
    let l = UnixListener::bind(path)?;
    l.set_nonblocking(true)?;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    if let Some(u) = owner { chown(path, Some(u), None)?; }
    Ok(l)
}

impl Keeper {
    fn new(file: PathBuf, folder: PathBuf) -> Result<Keeper, String> {
        let all = people::read(&file)?;
        fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        let card = Card::open(&all.iter().map(|p| p.screen.clone()).collect::<Vec<_>>())?;
        let control = door(&folder.join("control"), 0o666, None).map_err(|e| format!("control: {e}"))?;
        let mut k = Keeper { card, file, folder, places: Vec::new(), control, askers: Vec::new(), changed: false };
        for p in all { k.add(p)?; }
        Ok(k)
    }
    fn add(&mut self, who: Person) -> Result<(), String> {
        let uid = people::uid(&who.user).ok_or_else(|| format!("there's no account {}", who.user))?;
        let door = door(&self.folder.join(&who.user), 0o600, Some(uid)).map_err(|e| format!("{}: {e}", who.user))?;
        say(&format!("{} has {}", who.user, who.screen));
        self.places.push(Place { who, door, talk: None });
        Ok(())
    }

    /// The file says something else now: who's new gets a door, who's gone loses theirs, and things that changed hands are taken from whom they were.
    fn read_again(&mut self) -> Result<(), String> {
        let all = people::read(&self.file)?;
        self.changed = true;
        // (somebody who's here keeps their screen until they sign out: a desktop doesn't change screens under somebody's hands)
        for i in (0..self.places.len()).rev() {
            if !all.iter().any(|p| p.user == self.places[i].who.user) { self.leave(i); let p = self.places.remove(i); let _ = fs::remove_file(self.folder.join(&p.who.user)); say(&format!("{} has no place here any more", p.who.user)); }
        }
        self.card.share_out(&all.iter().map(|p| p.screen.clone()).collect::<Vec<_>>())?;
        let mut moved = Vec::new();
        for p in all {
            match self.places.iter_mut().find(|x| x.who.user == p.user) {
                Some(x) => {
                    let theirs = p.things.clone();
                    if let Some(t) = &mut x.talk { t.given.retain(|_, (path, g)| match g { Given::Thing(fd, key) if !theirs.contains(key) => { things::take_back(fd.as_raw_fd()); moved.push(path.clone()); false } _ => true }); }
                    moved.extend(things::all().into_iter().filter(|t| theirs.contains(&t.key) && !x.who.things.contains(&t.key)).map(|t| t.path));
                    x.who = p;
                }
                None => self.add(p)?,
            }
        }
        // (said anew, so the desktop it belongs to now asks for it)
        for m in moved { things::say_again(&m); }
        Ok(())
    }

    fn leave(&mut self, i: usize) {
        let Some(t) = self.places[i].talk.take() else { return };
        for (_, (_, g)) in t.given { self.take_back(g); }
        say(&format!("{} has gone; their screen is free again", self.places[i].who.user));
    }
    fn take_back(&self, g: Given) { match g { Given::Screen(l) => self.card.take_back(l), Given::Thing(fd, _) => things::take_back(fd.as_raw_fd()) } }

    fn open(&self, i: usize, path: &str) -> Result<(RawFd, Given), i32> {
        let who = &self.places[i].who;
        if self.card.is(path) {
            let l = self.card.lend(&who.screen).map_err(|e| { say(&format!("{} can't be lent {}: {e}", who.user, who.screen)); e.raw_os_error().unwrap_or(libc::EIO) })?;
            say(&format!("{} is lent {}", who.user, who.screen));
            return Ok((l.fd.as_raw_fd(), Given::Screen(l)));
        }
        let t = things::at(path).filter(|t| who.things.contains(&t.key)).ok_or(libc::EACCES)?;
        let fd = things::open(path).map_err(|e| e.raw_os_error().unwrap_or(libc::EIO))?;
        say(&format!("{} gets {} ({})", who.user, t.name, t.key));
        Ok((fd.as_raw_fd(), Given::Thing(fd, t.key)))
    }

    /// Something from somebody's desktop. False: it's gone.
    fn hear(&mut self, i: usize) -> bool {
        let Some(t) = &mut self.places[i].talk else { return true };
        let mut b = [0u8; 4096];
        match t.stream.read(&mut b) {
            Ok(0) => return false,
            Ok(n) => t.heard.extend(&b[..n]),
            Err(e) => return matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted),
        }
        loop {
            let Some(t) = &mut self.places[i].talk else { return true };
            let ask = match wire::take(&mut t.heard) { Ok(Some(a)) => a, Ok(None) => return true, Err(()) => return false };
            let told = match ask {
                Ask::Open => wire::tell(&t.stream, Tell::Opened, None).and_then(|_| wire::tell(&t.stream, Tell::Enable, None)),
                Ask::Close => wire::tell(&t.stream, Tell::Closed, None),
                Ask::Ping => wire::tell(&t.stream, Tell::Pong, None),
                Ask::Disabled => wire::tell(&t.stream, Tell::Disabled, None),
                Ask::OpenThing(path) => match self.open(i, &path) {
                    Ok((fd, g)) => {
                        let Some(t) = &mut self.places[i].talk else { return true };
                        let n = t.next;
                        t.next += 1;
                        t.given.insert(n, (path, g));
                        wire::tell(&t.stream, Tell::OpenedThing(n), Some(fd))
                    }
                    Err(e) => { let Some(t) = &self.places[i].talk else { return true }; wire::tell(&t.stream, Tell::No(e), None) }
                },
                Ask::CloseThing(n) => { let g = t.given.remove(&n); let r = wire::tell(&t.stream, Tell::ClosedThing, None); if let Some((_, g)) = g { self.take_back(g); } r }
                // (another text console isn't one person's to ask for: every screen would go)
                Ask::Other => wire::tell(&t.stream, Tell::No(libc::EPERM), None),
            };
            if told.is_err() { return false }
        }
    }

    /// Something from `control`, a line of JSON. Gives the answer; none when it has to wait for a key.
    fn answer(&mut self, a: usize, line: &str) -> Option<Value> {
        let v: Value = serde_json::from_str(line).unwrap_or_default();
        let no = |t: &str| Some(json!({ "error": t }));
        match v["ask"].as_str().unwrap_or("") {
            "who" => Some(json!({ "card": self.card.path, "screens": self.card.screens(), "people": self.places.iter().map(|p| json!({ "user": p.who.user, "screen": p.who.screen, "here": p.talk.is_some(), "things": p.who.things })).collect::<Vec<_>>() })),
            "things" => Some(json!({ "things": things::all().into_iter().map(|t| { let whose = self.places.iter().find(|p| p.who.things.contains(&t.key)).map(|p| p.who.user.clone()); json!({ "key": t.key, "name": t.name, "kind": t.kind, "whose": whose }) }).collect::<Vec<_>>() })),
            "again" if self.askers[a].root => Some(match self.read_again() { Ok(()) => json!({ "done": true }), Err(e) => json!({ "error": e }) }),
            // (only root may listen to keys, and only to ones that are nobody's: nobody's typing is heard through this)
            "press" if self.askers[a].root => {
                let free: Vec<(OwnedFd, Thing)> = things::all().into_iter().filter(|t| !self.places.iter().any(|p| p.who.things.contains(&t.key))).filter_map(|t| Some((things::open(&t.path).ok()?, t))).collect();
                if free.is_empty() { return no("nothing here is free") }
                self.askers[a].waits = Some((Instant::now() + Duration::from_secs(v["seconds"].as_u64().unwrap_or(30).min(120)), free));
                None
            }
            "again" | "press" => no("only the system may ask that"),
            _ => no("that isn't something to ask"),
        }
    }

    fn round(&mut self) {
        // (who each line of the list is: the control's door, each person's door and talk, each asker and what it waits for)
        #[derive(Clone, Copy)]
        enum Who { Control, Door(usize), Talk(usize), Asker(usize), Pressed(usize, usize) }
        let mut list = vec![(self.control.as_raw_fd(), Who::Control)];
        for (i, p) in self.places.iter().enumerate() { list.push((p.door.as_raw_fd(), Who::Door(i))); if let Some(t) = &p.talk { list.push((t.stream.as_raw_fd(), Who::Talk(i))); } }
        for (i, a) in self.askers.iter().enumerate() { list.push((a.stream.as_raw_fd(), Who::Asker(i))); if let Some((_, l)) = &a.waits { list.extend(l.iter().enumerate().map(|(n, t)| (t.0.as_raw_fd(), Who::Pressed(i, n)))); } }
        let mut polls: Vec<libc::pollfd> = list.iter().map(|l| libc::pollfd { fd: l.0, events: libc::POLLIN, revents: 0 }).collect();
        let soon = self.askers.iter().filter_map(|a| a.waits.as_ref()).map(|w| w.0.saturating_duration_since(Instant::now()).as_millis() as i32 + 1).min().unwrap_or(-1);
        if unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as u64, soon) } < 0 { return }
        let ready: Vec<Who> = polls.iter().zip(&list).filter(|(p, _)| p.revents != 0).map(|(_, l)| l.1).collect();
        let (mut gone, mut over) = (Vec::new(), Vec::new());
        self.changed = false;
        for w in &ready {
            // (the places aren't where they were: what else there is to hear is still there the next time)
            if self.changed { gone.clear(); break }
            match *w {
                Who::Control => while let Ok((s, _)) = self.control.accept() { let root = people::peer(&s) == Some(0); if s.set_nonblocking(true).is_ok() && self.askers.len() < 32 { self.askers.push(Asker { stream: s, heard: Vec::new(), root, waits: None }); } },
                Who::Door(i) => while let Ok((s, _)) = self.places[i].door.accept() {
                    // (one desktop for each: a second one is turned away)
                    if self.places[i].talk.is_none() && s.set_nonblocking(true).is_ok() { self.places[i].talk = Some(Talk { stream: s, heard: Vec::new(), given: BTreeMap::new(), next: 1 }); }
                },
                Who::Talk(i) => if !self.hear(i) { gone.push(i); },
                Who::Asker(a) => {
                    let mut b = [0u8; 4096];
                    match self.askers[a].stream.read(&mut b) { Ok(0) => over.push(a), Ok(n) => self.askers[a].heard.extend(&b[..n]), Err(e) if e.kind() == io::ErrorKind::WouldBlock => {} Err(_) => over.push(a) }
                    if self.askers[a].heard.len() > 1 << 16 { over.push(a); self.askers[a].heard.clear(); }
                    while let Some(n) = self.askers[a].heard.iter().position(|c| *c == b'\n') {
                        let line: Vec<u8> = self.askers[a].heard.drain(..=n).collect();
                        if let Some(v) = self.answer(a, &String::from_utf8_lossy(&line)) { let _ = writeln!(self.askers[a].stream, "{v}"); }
                    }
                }
                Who::Pressed(a, n) => {
                    let hit = self.askers[a].waits.as_ref().and_then(|w| w.1.get(n)).filter(|t| things::pressed(t.0.as_raw_fd())).map(|t| json!({ "key": t.1.key, "name": t.1.name, "kind": t.1.kind }));
                    if let Some(v) = hit { self.askers[a].waits = None; let _ = writeln!(self.askers[a].stream, "{v}"); }
                }
            }
        }
        for a in &mut self.askers { if a.waits.as_ref().is_some_and(|w| w.0 <= Instant::now()) { a.waits = None; let _ = writeln!(a.stream, "{}", json!({ "error": "nothing was pressed" })); } }
        for i in gone { self.leave(i); }
        over.sort();
        over.dedup();
        for a in over.into_iter().rev() { self.askers.remove(a); }
    }
}

fn main() {
    let mut a = std::env::args_os().skip(1).map(PathBuf::from);
    let (file, folder) = (a.next().unwrap_or_else(|| "/etc/brackhorn/people.json".into()), a.next().unwrap_or_else(|| "/run/brackhorn/people".into()));
    match Keeper::new(file, folder) {
        Ok(mut k) => { say("ready"); loop { k.round(); } }
        Err(e) => { eprintln!("{e}"); std::process::exit(1) }
    }
}
