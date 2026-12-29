//! Hum in Windows' own media controls: the volume pop-up, the lock screen, headset buttons and the music keys
//! of the keyboard, whichever app is in front.
use crate::{post, store::Row, Ev};
use windows::{core::{factory, HSTRING}, Foundation::{TimeSpan, TypedEventHandler, Uri}, Media::*, Storage::Streams::RandomAccessStreamReference, Win32::System::WinRT::ISystemMediaTransportControlsInterop};

pub struct Media { c: SystemMediaTransportControls, song: String, on: Option<bool> }
impl Media {
    pub fn new(h: isize) -> Option<Media> {
        let go = || -> windows::core::Result<SystemMediaTransportControls> {
            let f = factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
            let c: SystemMediaTransportControls = unsafe { f.GetForWindow(windows::Win32::Foundation::HWND(h as _))? };
            c.SetIsEnabled(true)?;
            c.SetIsPlayEnabled(true)?;
            c.SetIsPauseEnabled(true)?;
            c.SetIsStopEnabled(true)?;
            c.SetIsNextEnabled(true)?;
            c.SetIsPreviousEnabled(true)?;
            c.ButtonPressed(&TypedEventHandler::new(|_, e: windows::core::Ref<SystemMediaTransportControlsButtonPressedEventArgs>| {
                type B = SystemMediaTransportControlsButton;
                if let Some(e) = e.as_ref() { match e.Button()? { B::Play => post(Ev::Key(1)), B::Pause | B::Stop => post(Ev::Key(2)), B::Next => post(Ev::Key(3)), B::Previous => post(Ev::Key(4)), _ => {} } }
                Ok(())
            }))?;
            c.PlaybackPositionChangeRequested(&TypedEventHandler::new(|_, e: windows::core::Ref<PlaybackPositionChangeRequestedEventArgs>| { if let Some(e) = e.as_ref() { post(Ev::Seek(e.RequestedPlaybackPosition()?.Duration as f64 / 1e4)) } Ok(()) }))?;
            Ok(c)
        };
        Some(Media { c: go().ok()?, song: String::new(), on: None })
    }
    /// Says what's playing. Only what has changed is sent.
    pub fn show(&mut self, r: &Row, on: bool, at: f64) {
        let new = self.song != r.uri;
        if !new && self.on == Some(on) { return }
        (self.song, self.on) = (r.uri.clone(), Some(on));
        let _ = (|| -> windows::core::Result<()> {
            if new {
                let d = self.c.DisplayUpdater()?;
                d.SetType(MediaPlaybackType::Music)?;
                let m = d.MusicProperties()?;
                m.SetTitle(&HSTRING::from(&r.title))?;
                m.SetArtist(&HSTRING::from(&r.sub))?;
                if let Some(u) = crate::api::pick(&r.img, 300) { d.SetThumbnail(&RandomAccessStreamReference::CreateFromUri(&Uri::CreateUri(&HSTRING::from(u))?)?)? }
                d.Update()?;
            }
            self.c.SetPlaybackStatus(if on { MediaPlaybackStatus::Playing } else { MediaPlaybackStatus::Paused })?;
            let t = SystemMediaTransportControlsTimelineProperties::new()?;
            let span = |ms: f64| TimeSpan { Duration: (ms * 1e4) as i64 };
            t.SetEndTime(span(r.ms as f64))?;
            t.SetMaxSeekTime(span(r.ms as f64))?;
            t.SetPosition(span(at))?;
            self.c.UpdateTimelineProperties(&t)
        })();
    }
}
