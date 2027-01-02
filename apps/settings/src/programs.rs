//! Windows programs in Settings, Apps: the ones that are here, and a page for each (what it is, what it opens, how it runs, what it may use).

use std::collections::HashMap;

use brackhorn_programs::{human, install, run, space::{self, Files, Record, Way}, when};

use crate::page::{Block, Did, row};

#[derive(Default)]
pub struct Programs {
    list: Vec<Record>,
    sizes: HashMap<String, u64>,
    /// Whose page it is.
    pub open: Option<String>,
    ways: Vec<Way>,
    starts: bool,
    /// The looking that goes on: one that was started before it stops.
    pub round: u64,
}

pub enum Ask { Nothing, Back, Open(String), Show(String), Say(String), Problems(Record), Sure(&'static str, String, String, String) }

impl Programs {
    /// How it is right now.
    pub fn look(&mut self) {
        self.list = space::list().into_iter().filter(|r| !r.id.starts_with("once-")).collect();
        self.ways = run::ways();
        if self.open.as_ref().is_some_and(|o| !self.list.iter().any(|r| r.id == *o)) { self.open = None; }
        self.starts = self.open.as_ref().is_some_and(|o| install::starts(o));
    }
    pub fn all(&self) -> Vec<Record> { self.list.clone() }
    pub fn sized(&mut self, id: String, size: u64) { self.sizes.insert(id, size); }
    fn one(&self) -> Option<&Record> { self.open.as_ref().and_then(|o| self.list.iter().find(|r| r.id == *o)) }

    /// Among the apps: put before which app opens what.
    pub fn among(&self, mut page: Vec<Block>) -> Vec<Block> {
        if self.list.is_empty() { return page }
        let rows = self.list.iter().map(|r| {
            let size = self.sizes.get(&r.id).map(|s| format!("{}, made for Windows", human(*s))).unwrap_or_else(|| "Made for Windows".into());
            row(&r.title(), &if r.installed { size } else { format!("{size}. Opened from {}", std::path::Path::new(&r.from).file_name().unwrap_or_default().to_string_lossy()) }).icon("cube").button(&format!("win:{}", r.id), "Options")
        }).collect();
        let at = page.iter().position(|b| matches!(b, Block::Heading(h) if h == "Which app opens it")).unwrap_or(page.len());
        page.splice(at..at, [Block::Heading("Windows programs".into()), Block::Card(rows)]);
        page
    }

    pub fn page(&self) -> Option<Vec<Block>> {
        let r = self.one()?;
        let from = if r.maker.is_empty() { String::new() } else { format!("From {}. ", r.maker) };
        let at = when(r.at);
        let mut what = vec![row(&r.title(), &format!("{from}{} {at}. Made for Windows.", if r.installed { "Installed" } else { "First opened" })).main_button("win-open", "Open")];
        let size = self.sizes.get(&r.id).map_or("Adding up how much it takes".into(), |s| format!("Takes {}", human(*s)));
        what.push(row(&size, "Uninstalling takes its settings along. What you made with it stays.").button("win-show", "Show in Files").button("win-off", "Uninstall"));
        for (k, on) in &r.opens { what.push(row(&format!("Opens .{k} files"), &format!("Double-click one and {} opens it", r.name)).switch(&format!("win-opens:{k}"), *on)); }
        what.push(row("Start it when you sign in", "").switch("win-starts", self.starts));
        let (times, bad) = (|n: u64| format!("{n} time{}", if n == 1 { "" } else { "s" }), r.closed > 0 && r.closed * 4 >= r.used);
        // (a way that isn't on this PC can't be picked; the one it's set to is shown all the same)
        let mut ways = self.ways.clone();
        if !ways.contains(&r.way) { ways.insert(0, r.way); }
        Some(vec![
            Block::Back(r.name.clone()),
            Block::Card(what),
            Block::Heading("If something isn’t right".into()),
            Block::Card(vec![
                row(if r.used == 0 { "Not used yet" } else if bad { "It closes by itself" } else { "Working well" }, &format!("Used {}, closed by itself {}", times(r.used), times(r.closed))).button("win-look", "Look for problems"),
                row("How it runs", "Brackhorn picks the best way and remembers it").list("win-way", ways.iter().map(|w| w.name().to_string()).collect(), ways.iter().position(|w| *w == r.way)),
                row("Start fresh", "Its settings go back to new. Your files stay.").button("win-fresh", "Start fresh"),
            ]),
            Block::Heading("What it may use".into()),
            Block::Card(vec![
                row("Your files", match r.files { Files::Documents => "Only what’s in your Documents folder", Files::Ask | Files::None => "It asks each time it opens", Files::All => "Everything in your folder and on other drives" })
                    .choice("win-files", ["All", "Only Documents", "Ask"].map(String::from).to_vec(), Some(match r.files { Files::All => 0, Files::Documents => 1, _ => 2 })),
                row("The internet", "").switch("win-net", r.internet),
                row("Camera and microphone", "It asks when it wants them").switch("win-devices", r.devices),
            ]),
        ])
    }

    pub fn did(&mut self, id: &str, did: &Did) -> Ask {
        if let Some(p) = id.strip_prefix("win:") { self.open = Some(p.into()); self.look(); return Ask::Nothing }
        if id == "back" { self.open = None; return Ask::Back }
        let Some(r) = self.one().cloned() else { return Ask::Nothing };
        let on = *did == Did::Switched(true);
        let changed: Result<(), String> = match (id, did) {
            ("win-open", _) => return Ask::Open(r.id),
            ("win-show", _) => return Ask::Show(install::folder(&r).to_string_lossy().into_owned()),
            ("win-off", _) => return Ask::Sure("win-off", format!("Uninstall {}?", r.name), "The program and its settings go. What you made with it stays where it is.".into(), "Uninstall".into()),
            ("win-fresh", _) => return Ask::Sure("win-fresh", format!("Start {} fresh?", r.name), "It forgets its settings, as if it was just installed. Your files stay.".into(), "Start fresh".into()),
            ("win-look", _) => return Ask::Problems(r),
            ("win-starts", _) => install::set_starts(&r, on),
            ("win-net", _) => space::change(&r.id, |r| r.internet = on).map(|_| ()),
            ("win-devices", _) => space::change(&r.id, |r| r.devices = on).map(|_| ()),
            ("win-files", Did::Chose(i)) => space::change(&r.id, |r| r.files = [Files::All, Files::Documents, Files::Ask][(*i).min(2)]).map(|_| ()),
            ("win-way", Did::Chose(i)) => {
                let mut ways = self.ways.clone();
                if !ways.contains(&r.way) { ways.insert(0, r.way); }
                match ways.get(*i) { Some(w) => space::change(&r.id, |r| (r.way, r.picked) = (*w, true)).map(|_| ()), None => Ok(()) }
            }
            (o, _) => match o.strip_prefix("win-opens:") { Some(k) => install::set_opens(&r.id, k, on).map(|_| ()), None => Ok(()) },
        };
        self.look();
        changed.map_or_else(Ask::Say, |_| Ask::Nothing)
    }

    /// What was asked about first, and is wanted.
    pub fn sure(&mut self, id: &str) -> Result<(), String> {
        let Some(r) = self.one().cloned() else { return Ok(()) };
        let done = match id { "win-off" => install::uninstall(&r.id), "win-fresh" => install::fresh(&r.id), _ => Ok(()) };
        self.look();
        done
    }

    #[cfg(test)]
    pub fn example() -> Programs {
        let mut r = Record::new("Sketcher");
        (r.version, r.maker, r.installed, r.used, r.opens) = ("4.2".into(), "Northfield Software".into(), true, 6, vec![("skt".into(), true)]);
        Programs { sizes: [(r.id.clone(), 214 << 20)].into(), list: vec![r], open: None, ways: vec![Way::Ours, Way::Proton], starts: false, round: 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_has_its_place_and_its_page() {
        let mut p = Programs::example();
        let apps = vec![Block::Heading("Biggest first".into()), Block::Heading("Which app opens it".into())];
        let all = p.among(apps.clone());
        assert!(matches!(&all[1], Block::Heading(h) if h == "Windows programs") && all.len() == 4 && all[3] == apps[1]);
        assert!(p.page().is_none());
        p.open = Some("sketcher".into());
        let page = p.page().unwrap();
        let Block::Card(rows) = &page[1] else { panic!() };
        assert_eq!(rows.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["Sketcher 4.2", "Takes 214 MB", "Opens .skt files", "Start it when you sign in"]);
        assert_eq!(rows[0].sub, "From Northfield Software. Installed today. Made for Windows.");
        let Block::Card(rows) = &page[3] else { panic!() };
        assert_eq!((rows[0].title.as_str(), rows[0].sub.as_str()), ("Working well", "Used 6 times, closed by itself 0 times"));
        assert!(matches!(p.did("win-off", &Did::Pressed), Ask::Sure("win-off", ..)));
        assert!(matches!(p.did("back", &Did::Pressed), Ask::Back) && p.open.is_none());
    }
}
