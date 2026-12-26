# Chartmaker

Turn audio files, or links to songs and playlists, into full band songs for
[YARG](https://github.com/YARC-Official/YARG).

Give it a song and it writes drums, guitar, bass and vocals with words, from easy to expert.

- **Every instrument has its own sound**, so yours goes quiet when you miss.
- **Pro drums** tell toms from cymbals. Four-lane works too.
- **Star power, fills, hammer-ons and taps** are all in there.
- **Practice sections** like verse and chorus are named.

> So far it has mostly been used on Linux. If something goes wrong on Windows or Mac, please
> [report it](https://github.com/AndrewCromar/yarg-chartmaker/issues).

## Get it

Download the newest version from [Releases](https://github.com/AndrewCromar/yarg-chartmaker/releases):

| System | File | To install |
|---|---|---|
| Windows | `windows-setup.exe` | Open it |
| Mac with an Apple chip | `mac.dmg` | Open it and drag Chartmaker to Applications |
| Linux | `linux.tar.gz` | Unpack it and run `./install.sh` |

Chartmaker is then in your start menu or Applications, and offers new versions when
they come out. It asks GitHub for them each time it opens.

The first time, press **Download**. That gets the engine that listens to songs: about
2.5 GB, once. A graphics card makes it much faster, but it works without one.

To remove it, use **Installed apps** in Windows, drag it to the Trash on a Mac, or run
`~/.local/lib/yarg-chartmaker/install.sh --uninstall` on Linux. Your songs stay.
On a Mac, also delete `~/Library/Application Support/yarg-chartmaker` to get the space back.

The programs aren't signed. If Windows warns you, choose **More info**, then
**Run anyway**. On a Mac, try to open it once, then allow it under
**System Settings > Privacy & Security**.

## Use

1. Check the output folder at the top. **Autodetect** looks up YARG's songs folder. If
   YARG has none yet, add the one Chartmaker shows in YARG under **Settings > Songs**.
2. Drop in songs or folders, or paste a link. Each song takes a few minutes.
3. Restart YARG.

### From a link

- A playlist link adds every song in it. A link to one song in a playlist adds only that song.
- This uses [yt-dlp](https://github.com/yt-dlp/yt-dlp), which the first download includes
  if you don't have it.
- Songs the mix already has are found by their link or name and aren't downloaded again,
  unless you choose to replace them.
- Sites sometimes refuse a download for no clear reason, so each song gets up to 10 tries.
- Live streams and anything over an hour are skipped.
- Only use links to music you have permission to download.

MP3, OGG, FLAC, WAV and M4A work as they are. Opus and WMA need
[ffmpeg](https://ffmpeg.org/download.html) installed. Songs made by
[Stepmaker](https://github.com/AndrewCromar/stepmania-stepmaker) can be dropped in too.

### More settings

**Advanced** lets you pick the instruments, change a song's title and artist, and move
all of its notes if they're early or late. If *every* song is off by the same amount, use
the calibration in YARG's settings instead.

**Update mix…** makes the songs of earlier versions again. Songs whose notes were edited, or that
somebody else made, are only replaced if you pick them yourself. The old version is always kept as
a backup: **Open backups** is in the same window.

## Command line

The download also has `chartmaker`, which does the same without a window:

```bash
chartmaker setup
chartmaker make ~/Music/road-trip/*.mp3 -o "YARG Songs/Road Trip"
```

Run `chartmaker --help` for all the options.

## Limits

- The notes are written by a computer, so expect some odd ones. A good human charter still beats it.
- Easy can be busier than you'd expect from an official song.
- Keys, harmonies and pro guitar aren't made.

## Sharing songs

Finished songs contain a copy of the music. Only share ones whose music you have
permission to share. This repo ignores music and charts for that reason.

## Building

With [Rust](https://rustup.rs) installed:

```bash
cargo run --release -p chartmaker-app
cargo test --release --workspace
```

## Credits

**Built with [Autochart](https://github.com/dvar0/autochart)**, whose engine and models listen to
the song and write the notes. Chartmaker downloads them, and they have their own licenses: the program is
AGPL-3.0, and the models are for **non-commercial use only** (see its
[model license](https://github.com/dvar0/autochart/blob/main/LICENSE-MODELS.md)). Neither is part of this repo.

An unofficial fan project, not affiliated with YARG or Autochart. Built with Claude Code.

## License

Chartmaker's own code is under the [MIT license](LICENSE).
