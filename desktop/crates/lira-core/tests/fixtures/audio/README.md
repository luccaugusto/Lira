# Audio fixtures

Half a second of silence each, read by the `LoftyTagReader` tests. Regenerate from this directory:

```sh
ffmpeg -f lavfi -i color=c=red:s=1x1 -frames:v 1 /tmp/cover.png
TAGS=(-metadata title="Song Title" -metadata artist="Track Artist" -metadata album="Album Name"
      -metadata album_artist="Album Artist" -metadata track=2 -metadata disc=1 -metadata date=2001)
SILENCE=(-f lavfi -t 0.5 -i anullsrc=r=48000:cl=mono)

ffmpeg -y "${SILENCE[@]}" -i /tmp/cover.png -map 0 -map 1 -c:a libmp3lame -b:a 32k -c:v png \
  -disposition:v attached_pic -id3v2_version 3 "${TAGS[@]}" tagged.mp3
ffmpeg -y "${SILENCE[@]}" -i /tmp/cover.png -map 0 -map 1 -c:a flac -c:v png \
  -disposition:v attached_pic "${TAGS[@]}" tagged.flac
ffmpeg -y "${SILENCE[@]}" -c:a libmp3lame -b:a 32k -map_metadata -1 -id3v2_version 0 untagged.mp3
```

The Ogg muxer cannot attach a picture stream, so the Opus file carries the cover as a
`METADATA_BLOCK_PICTURE` comment (a base64 FLAC picture block):

```sh
PICTURE=$(python3 -c '
import base64, struct
d = open("/tmp/cover.png", "rb").read(); m = b"image/png"
print(base64.b64encode(struct.pack(">II", 3, len(m)) + m + struct.pack(">IIIIII", 0, 1, 1, 24, 0, len(d)) + d).decode())')
ffmpeg -y "${SILENCE[@]}" -c:a libopus -b:a 16k "${TAGS[@]}" -metadata METADATA_BLOCK_PICTURE="$PICTURE" tagged.opus
```
