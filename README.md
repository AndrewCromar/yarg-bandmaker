# Bandmaker

Turns songs into full band charts for [YARG](https://github.com/YARC-Official/YARG): drums, guitar, bass and
vocals with words, from easy to expert.

> **Early version.** It works from the command line only, and has only been tried on Linux.

## Using it

You need [Node.js](https://nodejs.org) 22 or newer and [ffmpeg](https://ffmpeg.org). A graphics card makes it much
faster.

```sh
cargo install --git https://github.com/AndrewCromar/yarg-bandmaker
bandmaker setup
bandmaker make "Artist - Title.mp3" --output "YARG Songs"
```

`setup` downloads about 1.8 GB once. Songs can be sound files, links (a whole playlist works too), or folders made by
[Stepmaker](https://github.com/AndrewCromar/stepmania-stepmaker). Then add the output folder in YARG's settings and
scan for songs.

Pick instruments with `--parts drums,guitar`.

## What it makes

Each song gets a folder with the charts, the cover, and a separate sound file for every instrument, so the game can
silence yours when you miss. The charts are written by a computer, so expect some odd notes.

Only use music you have the right to use, and don't share songs you make from music that isn't yours to share.

## Credits

**Built with [Autochart](https://github.com/dvar0/autochart)**, whose engine and models listen to the song and write
the charts. `setup` downloads them, and they have their own licenses: the program is AGPL-3.0, and the models are for
**non-commercial use only** (see its
[model license](https://github.com/dvar0/autochart/blob/main/LICENSE-MODELS.md)). Neither is included here.

Bandmaker's own code is under the [MIT license](LICENSE). It's a fan project and isn't part of YARG or Autochart.
