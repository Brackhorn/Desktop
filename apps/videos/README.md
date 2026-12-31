# Videos

Native Rust video player using the same toolkit and palette as Calculator.
Open a video from Files or press Ctrl+O. Space plays and pauses, Left/Right go five seconds (a minute with Ctrl), Up/Down
change the volume, `<` and `>` the speed, `c` turns subtitles on and off, `s` opens their menu, `q` what plays next, `n`/`p`
the next and the one before, `f` the whole screen.

Decoding uses one FFmpeg context that stays open across seeks, on the graphics card when it can (`BRACKHORN_VIDEOS_NO_CARD=1`
turns that off). Frames keep their own resolution on a layer of their own, which the graphics card fits to the window; the
window's page is over it, see-through, and drawn only when something on it changes. Sound goes through FFmpeg and PipeWire.
Where each video was left is in `$XDG_STATE_HOME/brackhorn/videos.json`. Lists are plain `.m3u8` files.

Building needs a C compiler, pkg-config and the headers of libavformat, libavcodec, libavutil and libswscale. `ffmpeg`,
`ffprobe` and PipeWire's `pw-cat` are used while it runs.
