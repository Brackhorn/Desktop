//! Numbers, progress and "look at me" on the bar's icons: what programs say about themselves (the signal launchers have listened to since Unity:
//! Discord, Telegram, browsers and others send it), what ours say over the desktop's own line, and notifications nobody has read.

use std::collections::HashMap;

use smithay::reexports::calloop::channel::Sender;
use zbus::zvariant::OwnedValue;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Badge {
    pub count: Option<i64>,
    /// 0 to 1.
    pub progress: Option<f32>,
    pub urgent: bool,
    /// Who said so: what a program said goes with it.
    from: String,
}

pub enum News { Says(String, String, HashMap<String, OwnedValue>), Gone(String) }

/// "application://org.telegram.desktop.desktop" is org.telegram.desktop.
pub fn app_of(uri: &str) -> String {
    let id = uri.rsplit("//").next().unwrap_or(uri).trim_matches('/');
    id.strip_suffix(".desktop").unwrap_or(id).to_lowercase()
}

/// What's on an icon now, after a program said these things. Whatever it doesn't name stays.
fn changed(was: Option<Badge>, from: &str, says: &HashMap<String, OwnedValue>, counted: &mut (i64, f64)) -> Option<Badge> {
    let on = |k: &str| says.get(k).and_then(|v| bool::try_from(v).ok());
    let whole = |v: &OwnedValue| i64::try_from(v).ok().or_else(|| i32::try_from(v).ok().map(i64::from)).or_else(|| u32::try_from(v).ok().map(i64::from)).or_else(|| u64::try_from(v).ok().map(|n| n as i64));
    let mut b = was.unwrap_or_default();
    b.from = from.into();
    if let Some(n) = says.get("count").and_then(whole) { counted.0 = n; if b.count.is_some() { b.count = Some(n); } }
    if let Some(p) = says.get("progress").and_then(|v| f64::try_from(v).ok()).filter(|p| p.is_finite()) { counted.1 = p.clamp(0.0, 1.0); if b.progress.is_some() { b.progress = Some(counted.1 as f32); } }
    if let Some(v) = on("count-visible") { b.count = v.then_some(counted.0); }
    if let Some(v) = on("progress-visible") { b.progress = v.then_some(counted.1 as f32); }
    if let Some(v) = on("urgent") { b.urgent = v; }
    if b.count == Some(0) { b.count = None; }
    (b.count.is_some() || b.progress.is_some() || b.urgent).then_some(b)
}

#[derive(Default)]
pub struct Badges { on: HashMap<String, Badge>, said: HashMap<String, (i64, f64)> }

impl Badges {
    /// True when something on the bar looks different now.
    pub fn heard(&mut self, news: News) -> bool {
        match news {
            News::Says(from, app, says) => {
                let was = self.on.get(&app).cloned();
                let now = changed(was.clone(), &from, &says, self.said.entry(app.clone()).or_default());
                let other = was != now;
                match now { Some(b) => { self.on.insert(app, b); } None => { self.on.remove(&app); } }
                other
            }
            News::Gone(from) => { let n = self.on.len(); self.on.retain(|_, b| b.from != from); n != self.on.len() }
        }
    }

    /// One of our own programs is this far with something; None when it's done.
    pub fn at(&mut self, app: &str, progress: Option<f32>) {
        let app = app.to_lowercase();
        let mut b = self.on.remove(&app).unwrap_or_default();
        b.progress = progress.filter(|p| p.is_finite()).map(|p| p.clamp(0.0, 1.0));
        if b.count.is_some() || b.progress.is_some() || b.urgent { self.on.insert(app, b); }
    }

    pub fn of(&self, ids: &[String]) -> Option<&Badge> { ids.iter().find_map(|i| self.on.get(i)) }

    /// Somebody looked: it needn't ask any more.
    pub fn looked(&mut self, ids: &[String]) -> bool {
        let mut any = false;
        for i in ids { if let Some(b) = self.on.get_mut(i) { any |= std::mem::take(&mut b.urgent); if b.count.is_none() && b.progress.is_none() { self.on.remove(i); } } }
        any
    }
}

/// Listens until the desktop ends.
pub fn listen(to: Sender<News>) {
    let _ = std::thread::Builder::new().name("brackhorn-badges".into()).spawn(move || {
        use zbus::{MatchRule, blocking::{Connection, MessageIterator, fdo::DBusProxy}, message::Type};
        let Ok(c) = Connection::session() else { return };
        let Ok(bus) = DBusProxy::new(&c) else { return };
        let rule = |of: &'static str, member: &'static str| MatchRule::builder().msg_type(Type::Signal).interface(of).and_then(|b| b.member(member)).map(|b| b.build());
        for r in [rule("com.canonical.Unity.LauncherEntry", "Update"), rule("org.freedesktop.DBus", "NameOwnerChanged")] {
            let Ok(r) = r else { return };
            if bus.add_match_rule(r).is_err() { return }
        }
        for m in MessageIterator::from(&c).flatten() {
            let head = m.header();
            let news = match (head.member().map(|m| m.as_str()), head.sender()) {
                (Some("Update"), Some(from)) if head.interface().is_some_and(|i| i.as_str() == "com.canonical.Unity.LauncherEntry") => m.body().deserialize::<(String, HashMap<String, OwnedValue>)>().ok().map(|(app, says)| News::Says(from.to_string(), app_of(&app), says)),
                (Some("NameOwnerChanged"), _) => m.body().deserialize::<(String, String, String)>().ok().filter(|n| n.0.starts_with(':') && n.2.is_empty()).map(|n| News::Gone(n.0)),
                _ => None,
            };
            if let Some(n) = news && to.send(n).is_err() { return }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn says(app: &str, what: Vec<(&str, OwnedValue)>) -> News { News::Says(":1.7".into(), app.into(), what.into_iter().map(|(k, v)| (k.to_string(), v)).collect()) }

    #[test]
    fn a_number_shows_while_its_wanted_and_goes_with_its_program() {
        let mut b = Badges::default();
        let of = |b: &Badges| b.of(&["discord".into()]).cloned();
        assert!(!b.heard(says("discord", vec![("count", 3i64.into())])), "nothing shows until it's asked to");
        assert!(b.heard(says("discord", vec![("count-visible", true.into())])));
        assert_eq!(of(&b).unwrap().count, Some(3));
        assert!(b.heard(says("discord", vec![("count", 5i64.into()), ("urgent", true.into())])));
        assert!(of(&b).unwrap().urgent && of(&b).unwrap().count == Some(5));
        assert!(b.looked(&["discord".into()]) && !of(&b).unwrap().urgent);
        assert!(b.heard(says("discord", vec![("progress", 0.25f64.into()), ("progress-visible", true.into())])));
        assert_eq!(of(&b).unwrap().progress, Some(0.25));
        assert!(!b.heard(News::Gone(":1.8".into())));
        assert!(b.heard(News::Gone(":1.7".into())) && of(&b).is_none());
    }

    #[test]
    fn our_own_say_how_far_they_are() {
        let mut b = Badges::default();
        b.at("brackhorn-files", Some(0.4));
        assert_eq!(b.of(&["brackhorn-files".into()]).unwrap().progress, Some(0.4));
        b.at("brackhorn-files", None);
        assert!(b.of(&["brackhorn-files".into()]).is_none());
        assert_eq!(app_of("application://Firefox.desktop"), "firefox");
    }
}
