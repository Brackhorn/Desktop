//! What's playing, for the desktop's sound panel and the media keys (MPRIS).
use std::{collections::HashMap, sync::{Arc, Mutex}};
use zbus::{blocking::{Connection, connection::Builder}, object_server::SignalEmitter, zvariant::{ObjectPath, OwnedValue, Value}};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Now { pub title: String, pub playing: bool, pub ready: bool, pub at: f64, pub long: f64, pub speed: f64, pub volume: f64, pub next: bool, pub previous: bool }

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ask { Toggle, Play, Pause, Next, Previous, By(f64), To(f64), Volume(f64), Speed(f64) }

type Act = Arc<dyn Fn(Ask) + Send + Sync>;
struct Root;
struct Player { now: Arc<Mutex<Now>>, act: Act }

const PATH: &str = "/org/mpris/MediaPlayer2";

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {}
    fn quit(&self) {}
    #[zbus(property)]
    fn can_quit(&self) -> bool { false }
    #[zbus(property)]
    fn can_raise(&self) -> bool { false }
    #[zbus(property)]
    fn has_track_list(&self) -> bool { false }
    #[zbus(property)]
    fn identity(&self) -> String { "Videos".into() }
    #[zbus(property)]
    fn desktop_entry(&self) -> String { "brackhorn-videos".into() }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> { vec!["file".into()] }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> { vec!["video/mp4".into(), "video/x-matroska".into(), "video/webm".into()] }
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn play_pause(&self) { (self.act)(Ask::Toggle) }
    fn play(&self) { (self.act)(Ask::Play) }
    fn pause(&self) { (self.act)(Ask::Pause) }
    fn stop(&self) { (self.act)(Ask::Pause) }
    fn next(&self) { (self.act)(Ask::Next) }
    fn previous(&self) { (self.act)(Ask::Previous) }
    fn seek(&self, by: i64) { (self.act)(Ask::By(by as f64 / 1e6)) }
    fn set_position(&self, _track: ObjectPath<'_>, to: i64) { (self.act)(Ask::To(to as f64 / 1e6)) }
    fn open_uri(&self, _uri: String) {}

    #[zbus(property)]
    fn playback_status(&self) -> String { let n = self.now.lock().unwrap(); if !n.ready { "Stopped" } else if n.playing { "Playing" } else { "Paused" }.into() }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        let n = self.now.lock().unwrap();
        let mut m = HashMap::new();
        let mut put = |k: &str, v: Value<'_>| if let Ok(v) = OwnedValue::try_from(v) { m.insert(k.to_string(), v); };
        put("mpris:trackid", Value::from(ObjectPath::from_static_str_unchecked("/org/brackhorn/videos/now")));
        put("mpris:length", Value::from((n.long * 1e6) as i64));
        put("xesam:title", Value::from(n.title.clone()));
        m
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 { (self.now.lock().unwrap().at * 1e6) as i64 }
    #[zbus(property)]
    fn rate(&self) -> f64 { self.now.lock().unwrap().speed }
    #[zbus(property)]
    fn set_rate(&self, v: f64) { (self.act)(Ask::Speed(v)) }
    #[zbus(property)]
    fn minimum_rate(&self) -> f64 { 0.5 }
    #[zbus(property)]
    fn maximum_rate(&self) -> f64 { 2.0 }
    #[zbus(property)]
    fn volume(&self) -> f64 { self.now.lock().unwrap().volume }
    #[zbus(property)]
    fn set_volume(&self, v: f64) { (self.act)(Ask::Volume(v)) }
    #[zbus(property)]
    fn can_go_next(&self) -> bool { self.now.lock().unwrap().next }
    #[zbus(property)]
    fn can_go_previous(&self) -> bool { self.now.lock().unwrap().previous }
    #[zbus(property)]
    fn can_play(&self) -> bool { self.now.lock().unwrap().ready }
    #[zbus(property)]
    fn can_pause(&self) -> bool { self.now.lock().unwrap().ready }
    #[zbus(property)]
    fn can_seek(&self) -> bool { self.now.lock().unwrap().ready }
    #[zbus(property)]
    fn can_control(&self) -> bool { true }
}

/// Kept for as long as the player is; without a session bus there's just nobody to tell.
pub struct Bus { now: Arc<Mutex<Now>>, tell: std::sync::mpsc::Sender<()> }

impl Bus {
    pub fn start(act: impl Fn(Ask) + Send + Sync + 'static) -> Bus {
        let now = Arc::new(Mutex::new(Now::default()));
        let (tell, told) = std::sync::mpsc::channel();
        let (shared, act): (_, Act) = (now.clone(), Arc::new(act));
        std::thread::spawn(move || {
            let made = || -> zbus::Result<Connection> {
                Builder::session()?.serve_at(PATH, Root)?.serve_at(PATH, Player { now: shared, act })?.name(format!("org.mpris.MediaPlayer2.brackhorn_videos.instance{}", std::process::id()))?.build()
            };
            let Ok(bus) = made() else { return };
            while told.recv().is_ok() {
                let Ok(player) = bus.object_server().interface::<_, Player>(PATH) else { return };
                let e: &SignalEmitter<'_> = player.signal_emitter();
                let p = player.get();
                let _ = zbus::block_on(async {
                    p.playback_status_changed(e).await?;
                    p.metadata_changed(e).await?;
                    p.rate_changed(e).await?;
                    p.can_go_next_changed(e).await?;
                    p.can_go_previous_changed(e).await?;
                    p.can_play_changed(e).await?;
                    p.can_pause_changed(e).await?;
                    p.can_seek_changed(e).await
                });
            }
        });
        Bus { now, tell }
    }

    pub fn say(&self, now: Now) {
        let mut was = self.now.lock().unwrap();
        // (where it is changes all the time, and is asked for)
        let same = Now { at: 0.0, volume: 0.0, ..was.clone() } == Now { at: 0.0, volume: 0.0, ..now.clone() };
        *was = now;
        drop(was);
        if !same { let _ = self.tell.send(()); }
    }
}
