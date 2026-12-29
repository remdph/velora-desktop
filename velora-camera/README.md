# Velora Camera

Photos, videos and QR codes, without the camera application of Windows, which needs Explorer.

| File | What it does |
| --- | --- |
| `camera.rs` | The window: what is seen, the buttons, keyboard and mouse |
| `device.rs` | The cameras, through Media Foundation: which ones there are, their modes, what they see and what they let change |
| `picture.rs` | Zoom, photos, and the frames of a video |
| `codes.rs` | Reads QR codes |

Videos are recorded by the part of [`velora-core`](../velora-core/) that Capture uses too: it keeps the pace, joins the microphone and hands everything to ffmpeg.

- Photos and videos go to the camera roll of Windows, or to the folder of *Settings → Camera*.
- The picture is seen as in a mirror, and saved as others see you.
- The camera is off while the window is minimised, unless it is recording.
- Codes are read on the computer. Only `https`, `http` and `mailto` addresses can be opened, and only when you click *Open*.

| Key | |
| --- | --- |
| `Space`, `Enter` | Take the photo, or start and stop the video |
| `↑`, `↓` | Video, photo or codes |
| `+`, `-`, wheel | Zoom |
| `P` | Pause the video |
| `Esc` | Stop the timer |
