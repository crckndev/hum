# Hum

A tiny music player for Windows that plays from your Spotify account. One 2 MB file, no browser inside.

![Hum's home page](docs/home.png)

*Placeholder art. It looks a lot better with real album covers.*

> **You need Spotify Premium.** Hum plays through Spotify's own audio engine, and Spotify only gives keys for it to Premium accounts. Hum does not work with a free account.

With music on, Hum and Spotify's audio engine together took 7 to 14 MB of RAM on the PC it was made on.

Hum is a hobby project. It is not made, endorsed or supported by Spotify.

## What it does

- **Shuffle that shuffles.** Every song of a list plays once before any comes back, artists are kept apart, and what you heard last comes last.
- **Never stops.** After a list or a single song come songs that belong with it. Hum finds them by looking at which artists people put in the same playlists.
- **Made for you.** A handful of mixes a day from the artists you play most, and *New to you*, with only artists you don't know yet.
- **Bass boost.** Warm, Deep or Insane, up to 24 dB at 50 Hz, with a limiter so it never clips.
- **Lyrics** that move along with the song. Click a line to jump there.
- **Queue** you can drag, trim and save as a playlist.
- **Everything has a page.** Click any artist or album name.
- Playlists, podcasts that remember your place, search with filters and pasted links, history, sleep timer, mini player, other devices, media keys.

## What it looks like

Dark, with round covers, and the whole window takes on the colours of the song that's playing. The bar at the bottom is one pane of glass, and its lower edge is the time slider.

> **The screenshots might look like garbage, because there are no album covers in them.** The music is made up and the covers are simple placeholder shapes. Trust me, it looks a lot better with real album covers.

| The song that's on | Lyrics |
|---|---|
| ![The big view of a song](docs/now.png) | ![Lyrics](docs/lyrics.png) |
| **An artist** | **Search** |
| ![An artist's page](docs/artist.png) | ![Search](docs/search.png) |
| **The queue** | **Bass boost** |
| ![The queue](docs/queue.png) | ![Bass boost](docs/bass.png) |

## How it works

- **The sound** comes from Soloist, Spotify's official player without a window. Hum downloads it from Spotify, starts it in the background and tells it what to play over a connection inside your PC.
- **Your library, search and playlists** come from Spotify's Web API, through a developer app you create yourself. That takes a few minutes, once.
- **The order of the songs** is Hum's own. It works out the shuffle, remembers what you heard lately, and hands Spotify the songs as they're needed.
- **Songs that fit** are found by reading public playlists an artist is in and counting who else keeps turning up there.
- **The bass boost** picks up the engine's sound, works on the low notes, and plays the result instead. When it's off, nothing touches the sound.
- **The window** is drawn by Hum itself, on the processor, without a browser or a graphics framework. That is why it's so small.

## What you need

- Windows 11, 64-bit. Windows 10 should work but hasn't been tried.
- **Spotify Premium.** A free account won't work.
- An internet connection. There is no offline mode.

## Setting it up

1. Download `Hum.zip` from the [latest release](../../releases/latest) and put `Hum.exe` in a folder of its own.
2. Start it. It walks you through three steps, once:
   - **Connect your library.** Create an app on [Spotify's developer site](https://developer.spotify.com/dashboard/create). Any name works. Add `http://127.0.0.1:8898/callback` as the redirect URI, tick *Web API*, save, and paste the Client ID into Hum.
   - **Turn on the sound.** Create a [Soloist key](https://developer.spotify.com/dashboard/soloist) and paste it. Soloist is Spotify's own audio engine. Hum downloads it from Spotify.
   - **Pick Hum in Spotify.** Open Spotify on your phone or PC, play anything, tap the devices icon and choose Hum.

Everybody needs their own Client ID and key. Don't share yours.

Windows may warn about an unknown publisher, because Hum isn't signed.

## Keys

| | | | |
|---|---|---|---|
| Search | just type | Queue | Ctrl+U |
| Play or pause | Space | Lyrics | Ctrl+Y |
| Next, previous | Ctrl+Right, Left | Bass boost | Ctrl+B |
| Shuffle | Ctrl+S | Find in a list | Ctrl+F |
| Repeat | Ctrl+R | New playlist | Ctrl+N |
| Like | Ctrl+L | Mini player | Ctrl+M |
| Louder, quieter | Ctrl+Up, Down | History | Ctrl+H |
| Zoom | Ctrl+Plus, Minus | Quit | Ctrl+Q |

Closing the window only tucks Hum away. *Quit* is behind the three dots.

## Your data

- Everything stays in the folder Hum is in: `data` holds your settings, history and sign-in, `engine` holds Spotify's player. Delete the folder and it's gone.
- The sign-in is encrypted with your Windows account. Even so, **never share a folder you've signed in with**. Share the download instead.
- Hum talks to Spotify. Only if you open the lyrics does it also ask [lrclib.net](https://lrclib.net), sending the song's title and artist. Once a day it asks GitHub whether there is a new version, which you can turn off behind the three dots. There is no tracking and no server of its own.

## Good to know

- Sound comes from Spotify's own engine, so its quality is Spotify's. Hum can't save music or play it offline.
- Spotify doesn't let small apps read its own mixes, such as Discover Weekly. Pressing play on them still works.
- Editing playlists and following artists need permissions Hum asks for the first time you use them.

## Building it

You need [Rust](https://rustup.rs) and Visual Studio's C++ build tools.

```
cargo build --release
```

The result is `target\release\hum.exe`.

`cargo test` runs the small tests. The big ones play whole evenings of music against a pretend Spotify, with breaks, crashes and lost connections. They need Python 3:

```
cargo build --profile quick --features dev
python playtest/run.py
```

| File | What's in it |
|---|---|
| `main.rs` | the window |
| `ui.rs`, `pop.rs`, `page.rs`, `now.rs` | the screens, and what plays when |
| `mix.rs` | shuffle, and what to pick |
| `api.rs`, `net.rs` | Spotify's Web API |
| `engine.rs` | running and steering Soloist |
| `bass.rs` | the bass boost |
| `gfx.rs`, `text.rs` | drawing, on the CPU |
| `words.rs`, `media.rs`, `store.rs` | lyrics, Windows' media controls, files |

## Licence

[MIT](LICENSE) for the code here. Spotify's Soloist is not part of it: each copy of Hum fetches it from Spotify, and [Spotify's terms](https://www.spotify.com/legal/end-user-agreement/) apply to it. Spotify is a trademark of Spotify AB. For personal, non-commercial use.
