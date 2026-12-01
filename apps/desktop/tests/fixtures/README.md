# Synthetic audio fixture

`audio-tone.mp3` is an original 0.2-second 440 Hz sine wave, generated locally for offline
decoder tests. It contains no user recording or service content. Same MIT OR Apache-2.0
license as Serein. Generation command (FFmpeg is development-only, never bundled):

```sh
ffmpeg -f lavfi -i 'sine=frequency=440:sample_rate=24000:duration=0.2' -ac 1 -c:a libmp3lame -b:a 64k -map_metadata -1 -write_xing 0 audio-tone.mp3
```


`audio-tone.m4a` (AAC-LC, movie index after the audio), `audio-tone-alac.m4a` (ALAC,
index first) and `audio-tone.flac` are the same kind of original 0.2-second 440 Hz tone, each
tagged with the synthetic title `Synthetic` so tests can prove metadata never reaches the
demuxer. Same license; generated with:

```sh
ffmpeg -f lavfi -i 'sine=frequency=440:sample_rate=24000:duration=0.2' -ac 1 -c:a aac -b:a 48k -map_metadata -1 -metadata title=Synthetic audio-tone.m4a
ffmpeg -f lavfi -i 'sine=frequency=440:sample_rate=24000:duration=0.2' -ac 1 -c:a alac -map_metadata -1 -metadata title=Synthetic -movflags +faststart audio-tone-alac.m4a
ffmpeg -f lavfi -i 'sine=frequency=440:sample_rate=24000:duration=0.2' -ac 1 -c:a flac -map_metadata -1 -metadata title=Synthetic audio-tone.flac
```


`video.mov` is an original three-second 320x180/24fps animated test pattern with
440 Hz mono AAC audio. It uses the same MIT OR Apache-2.0 license as Serein,
contains no account media, and is included only in tests/demo builds. Reproduce:

```sh
ffmpeg -f lavfi -i testsrc2=size=320x180:rate=24 -f lavfi -i sine=frequency=440:sample_rate=48000 -t 3 -c:v libx264 -pix_fmt yuv420p -c:a aac -movflags +faststart video.mov
```

The `video-silent.mov` variant remuxes `video.mov` with `-an -c:v copy`.
`video-short-audio.mov` keeps its three-second video and substitutes a generated
0.5-second 440 Hz AAC tone. Both check that video continues when audio is absent or ends first.

## Synthetic HEIC fixture

`heic-large.heic` is an original 6000x4000 solid RGB (64, 128, 192) image,
under the same MIT OR Apache-2.0 license as Serein. It contains no account media.
The fixture is embedded only by the debug/demo HEIC check, never a normal release.
It exercises successful WIC decoding and scaling of a source whose full RGBA
output (96,000,000 bytes) exceeds the composer allocation ceiling. Pixel assertions
allow a small tolerance for HEVC color conversion. The fixture explicitly declares
BT.709 primaries/matrix, sRGB transfer and full-range samples.

Generated using development-only pillow-heif 1.8.0 and Pillow 12.3.0:

```python
from PIL import Image
import pillow_heif
pillow_heif.from_pillow(Image.new("RGB", (6000, 4000), (64, 128, 192))).save(
    "heic-large.heic", quality=100, enc_params={"preset": "ultrafast"},
    save_nclx_profile=True, matrix_coefficients=1, color_primaries=1,
    transfer_characteristics=13, full_range_flag=1
)
```

Neither generation dependency is installed by Cargo or bundled with Serein.
The successful Windows decode check requires the installed HEIF/HEVC codecs.

`video-wide.mov` is an original two-frame, 4096×64 solid blue H.264 movie without
sound, under the same MIT OR Apache-2.0 license. It checks native decoding of a source
wider than the playback texture edge, fitted to 3840×60. It contains no account media
and is embedded only in decoder tests. Generated with FFmpeg 6.1.1:

```sh
ffmpeg -f lavfi -i color=c=blue:s=4096x64:r=1 -frames:v 2 -c:v libx264 -threads 2 -preset ultrafast -crf 30 -pix_fmt yuv420p -movflags +faststart video-wide.mov
```

## Synthetic VP9 and AV1 fixtures

`video-vp9-opus.webm`, `video-av1-opus.webm` and `video-av1-aac.mp4` are original
two-second 320x180/24fps animated test patterns with a 440 Hz stereo tone, one keyframe
per second. They use the same MIT OR Apache-2.0 license as Serein, contain no account
media, and are embedded only in decoder tests (probe, WebM demuxer, the owned lane's
VideoToolbox, rav1d and Opus/AAC paths). Generated with development-only FFmpeg 9.1
(libvpx-vp9, SVT-AV1 4.3.0, libopus):

```sh
ffmpeg -f lavfi -i testsrc2=size=320x180:rate=24 -f lavfi -i sine=frequency=440:sample_rate=48000 -t 2 -c:v libvpx-vp9 -b:v 150k -g 24 -pix_fmt yuv420p -c:a libopus -b:a 24k -ac 2 -map_metadata -1 -fflags +bitexact video-vp9-opus.webm
ffmpeg -f lavfi -i testsrc2=size=320x180:rate=24 -f lavfi -i sine=frequency=440:sample_rate=48000 -t 2 -c:v libsvtav1 -preset 8 -crf 45 -g 24 -pix_fmt yuv420p -c:a libopus -b:a 24k -ac 2 -map_metadata -1 -fflags +bitexact video-av1-opus.webm
ffmpeg -f lavfi -i testsrc2=size=320x180:rate=24 -f lavfi -i sine=frequency=440:sample_rate=48000 -t 2 -c:v libsvtav1 -preset 8 -crf 45 -g 24 -pix_fmt yuv420p -c:a aac -b:a 48k -ac 2 -map_metadata -1 -fflags +bitexact -movflags +faststart video-av1-aac.mp4
```
