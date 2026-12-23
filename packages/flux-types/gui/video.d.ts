// Video playback and recording (gui-enabled runtime only), VP9 or VP8 (8-bit
// 4:2:0) with Opus in WebM. The imperative primitive;
// @solidrt/core wraps it with SolidJS reactivity. There is no video element:
// a texture player's `texture` id is displayed with <texture>/<d-texture>,
// and a richer Video component composes in a higher layer. A plane player
// (Android) has no texture at all: the platform composites the decoded
// picture fullscreen beneath the UI. Both players run off the frame loop
// (demux, decode, the clock, frame selection and audio on their own
// threads; a texture player's frames are shown at the UI's cadence, the
// way a browser's compositor shows a video's) and both stream: the source
// may be a URL, read as it plays.

declare module "flux:video" {
  import type { FluxFile } from "flux:fs"
  import type { TextureId } from "flux:gpu"

  /**
   * What went wrong with a stream, for the app to key on:
   * - "network": the source could not be opened or stopped delivering (an
   *   unreachable or failing server, an unreadable file, a truncated body);
   * - "decode": the bytes are not a stream the decoders can follow;
   * - "unsupported": a stream, codec or feature this player does not play;
   * - "no-plane": no video plane (not on this platform, or one is open).
   * An app falling back from a plane to a texture keys on "no-plane" only:
   * a network error would fail the texture the same way.
   */
  export type VideoErrorKind = "network" | "decode" | "unsupported" | "no-plane"

  /** The Error `open` rejects with and `error()` returns. */
  export interface VideoError extends Error {
    kind: VideoErrorKind
  }

  /** Controls and facts shared by both kinds of player. */
  export type VideoTransport = {
    /** Frame width in pixels, at open. */
    width: number
    /** Frame height in pixels, at open. */
    height: number
    /**
     * Duration in seconds; undefined when the source has no known end (a
     * live stream, a container written to a pipe).
     */
    duration: number | undefined
    /** Whether the file has a playable audio track. */
    hasAudio: boolean
    /**
     * Whether `seek` does anything. False for a source that cannot be read
     * at an offset (an HTTP response without Range support); `seek` is
     * then a no-op.
     */
    seekable: boolean
    /**
     * Scale the audio track's volume (1.0 = unchanged, 0 = silent), ramped
     * over `rampMs` like a flux:audio playback's gain. The track also obeys
     * flux:audio's master gain and, when opened with `bus`, that bus's gain
     * and pause. A no-op without an audio track.
     *
     * In headless playback (the stepped clock of a test or capture) the
     * track is silent: it is still decoded and clocked, but its sound
     * would run in real time out of step with the frames, so it plays at
     * gain 0 and `setGain` is a no-op.
     */
    setGain(gain: number, options?: { rampMs?: number }): void
    /** Start or resume playback. */
    play(): void
    /** Pause playback (the current frame stays displayed). */
    pause(): void
    /**
     * Seek to a time in seconds. Lands on the frame at that time (decoding
     * from the preceding keyframe); while paused the target frame is shown.
     * A no-op when `seekable` is false.
     */
    seek(seconds: number): void
    /** Whether playback is running. */
    playing(): boolean
    /**
     * Presentation time of the displayed frame, in seconds: for a texture
     * player the frame on screen (the one the compositor last latched),
     * for a plane the frame last released to the surface.
     */
    currentTime(): number
    /**
     * Whether the last frame has been displayed. A failure does not set
     * it: see `error`.
     */
    finished(): boolean
    /**
     * Whether playback is held for the source to catch up: playing, with
     * the picture and the sound paused until enough is read ahead.
     */
    buffering(): boolean
    /**
     * The failure that stopped playback, if one did: the reader could not
     * read on, the decoder could not be opened ("unsupported" when the
     * device has none for the codec, "decode" when it does not open), or
     * the decoder gave up. Playback stops where it was
     * (`playing()` goes false, the last frame stays up); a `seek` retries
     * the source. The same object `failed` resolves with.
     */
    error(): VideoError | undefined
    /**
     * Resolves with the failure that stops playback, once, or with
     * undefined when the player closes without one. What a reactive layer
     * watches instead of polling `error()`.
     */
    failed: Promise<VideoError | undefined>
    /** Stop playback and release everything the player holds. */
    close(): void
  }

  /**
   * A texture player: frames are decoded off the frame loop and shown in
   * a GPU texture at the UI's cadence, each at the frame closest to its
   * time.
   */
  export type VideoPlayer = VideoTransport & {
    /**
     * GPU texture id decoded frames land in (use as a texture source).
     * Holds the current frame; black until playback starts.
     */
    texture: TextureId
  }

  /**
   * A plane player: the decoder renders into the platform's own video
   * surface, fullscreen beneath the UI, on the video's clock. Exists from
   * open until close; one at a time. The UI draws over it wherever it
   * paints, and the window's uncovered pixels show the video. Its audio
   * track plays on the default output, in sync with the picture.
   */
  export type VideoPlane = VideoTransport

  /**
   * A video source: a path resolved like file() paths (through the app's
   * assets in a packed app), an http: or https: URL, or a file() from
   * flux:fs (a packed asset is read out of the exe). Any other scheme
   * throws. A URL is read by the runtime directly: no disk cache, no
   * dev-server proxying, so the device must reach the host itself.
   */
  /**
   * What `open` plays: a path or http(s) URL (the one source rule), a
   * `file()`, or a `ReadableStream<Uint8Array>` of WebM bytes (a p2p or
   * socket stream's `readable`, a fetch body, a recording's `readable`):
   * its chunks are pulled on the JS thread as the player consumes them,
   * closing the player cancels it, and it is unseekable with no known
   * duration.
   */
  export type VideoSource = string | FluxFile | ReadableStream<Uint8Array>

  export type VideoOpenOptions = {
    /** Where the picture goes: a texture (default) or the platform's video plane. */
    present?: "texture"
    /**
     * Play live, this many seconds behind the newest frame delivered (see
     * `record` without `to`): the source is paced by its sender, a stall
     * is a real stall, and the player holds only the frames the latency
     * asks for. Playback settles that far behind the live edge, a backlog
     * beyond it (a stall's bytes arriving at once, a pause) is skipped
     * back to the latency (the frames up to it decoded unshown, which
     * shows as `buffering`), and a play after a pause resumes at the live
     * edge. The floor is 0.15 s, about five frames at 30 fps: a smaller
     * value is raised to it silently. The floor is in time, not frames,
     * so a source at a low frame rate (a screencast at 10 fps) wants a
     * larger latency, a few of its frame intervals. Absent, a stream
     * without an end plays as delivered with a file's deep buffer and
     * never catches up. Seeks do nothing on a stream either way.
     */
    latency?: number
    /**
     * Seconds the sound's output path (the device buffer, the mixer, the
     * speakers or an HDMI or Bluetooth link) delays the sound behind the
     * picture. The player holds the picture back by this much, so the two
     * reach the viewer together. Absent, 0.06 s, the delay of a TV's own
     * speakers. An external speaker has its own delay: let the user set it
     * (a settings screen), checked by eye and ear on a flash-and-beep
     * clip. A negative or non-finite value throws.
     */
    audioDelay?: number
    /**
     * The flux:audio bus the audio track plays on (a plain name created by
     * use), so `setBusGain`, `pause({ bus })` and `stop({ bus })` reach it.
     * Omitted, the track plays under the master gain alone.
     */
    bus?: string
    /**
     * Aborting it abandons the open: the promise rejects with the signal's
     * reason and the source is closed.
     */
    signal?: AbortSignal
    /**
     * `false`: an http(s) source takes no per-host slot of `fetch`. By
     * default it takes one while its request is open, a paused player
     * included (see the global `fetch` for the slots). Other sources take
     * none either way. A value that is not a boolean throws.
     */
    slot?: boolean
  }

  export type VideoPlaneOptions = {
    present: "plane"
    /** How the picture fits the window: letterboxed (default) or cropped to fill. */
    fit?: "contain" | "cover"
    /** Play live, this many seconds behind the newest frame (see VideoOpenOptions). */
    latency?: number
    /** Seconds the sound's output path delays the sound (see VideoOpenOptions). */
    audioDelay?: number
    /** The flux:audio bus the audio track plays on (see VideoOpenOptions). */
    bus?: string
    /** Aborting it abandons the open (see VideoOpenOptions). */
    signal?: AbortSignal
    /** `false`: an http(s) source takes no per-host slot (see VideoOpenOptions). */
    slot?: boolean
  }

  /**
   * Open a video (WebM with VP9 or VP8 (8-bit 4:2:0) video, i.e. VP9
   * profile 0; Opus audio plays, other audio tracks are ignored). The
   * container names the codec, so the app passes nothing. Playback starts paused;
   * call `play()`. Rejects with a VideoError: "network" when the source
   * cannot be opened (or does not answer within the open timeout),
   * "unsupported" when the header names a container, codec or profile this
   * player does not play, "no-plane" for `present: "plane"` on a platform
   * without a video plane (Android only) or while another plane is open or
   * opening. The header is read off the JS thread; the promise resolves
   * once the player (and, for a plane, the plane) exists. The decoder is
   * opened after that, on the player's own thread: a device with no decoder
   * for the codec fails the player with "unsupported", and a decoder that
   * does not open with "decode", through `error()` and `failed`, not as a
   * rejection of `open`.
   *
   * Encode with `ffmpeg -c:v libvpx-vp9 -c:a libopus out.webm` (or
   * `-c:v libvpx` for VP8); VP9, VP8 and Opus are royalty-free, so the
   * decoders ship on every platform.
   */
  export function open(source: VideoSource, options?: VideoOpenOptions): Promise<VideoPlayer>
  export function open(source: VideoSource, options: VideoPlaneOptions): Promise<VideoPlane>

  /**
   * What a recording takes its picture and sound from. The picture is a
   * camera session (anything carrying its texture id: a `CameraSession`
   * of flux:camera, or `{ texture: cam.texture()! }` from core's
   * createCamera), recorded at its open size, or a render tree node by
   * id (`{ node: ref.id }`, the id `captureSnapshot` takes): the window
   * node records the whole window as it is on screen (window shader
   * applied), any other node records its painted box cut out of the
   * window, overlapping content included, following the box when it
   * moves and recording nothing while it has none (hidden). The sound is
   * the microphone session (anything carrying its id), at a rate Opus
   * takes (8, 12, 16, 24 or 48 kHz; the default 16 kHz is). At least one.
   */
  /** A video codec `record` encodes with: VP9 or VP8 (8-bit 4:2:0). */
  export type VideoCodec = "vp9" | "vp8"

  export type RecordSources = {
    video?: { texture: TextureId } | { node: number }
    audio?: { id: number }
  }

  export type RecordOptions = {
    /**
     * The WebM file the clip is written to (created, or truncated). Omitted,
     * the recording is live: the container's bytes come out of the handle's
     * `readable` as they are made (one chunk per frame or audio packet), in
     * the writer's stream form (no seek index, no duration) under the live
     * encoder settings (constant bitrate, error-resilient frames), for
     * `open(readable, { latency })` on the other end of a transport:
     * `rec.readable.pipeTo(stream.writable)`.
     */
    to?: FluxFile
    /**
     * The encoded picture size in pixels. A node source scales into it
     * (one dimension given: the other follows the source's aspect; none:
     * the source's own pixel size, so the window's at the display scale);
     * the size is fixed for the clip and stays even. A camera records at
     * its open size: a different one rejects.
     */
    width?: number
    height?: number
    /**
     * Video bitrate in bits per second. Default: a budget from the frame
     * size and rate (about 0.9 Mbit/s for 640x480 at 30 fps, 2.8 for
     * 720p30).
     */
    videoBitrate?: number
    /** Audio bitrate in bits per second. Default 32000, transparent for mono voice. */
    audioBitrate?: number
    /**
     * The nominal frame rate the encoder budgets for (default 30). Frames
     * keep their own capture times: a camera slower than this yields fewer
     * frames, a camera faster than the encoder loses frames, and the clip
     * keeps real time either way.
     */
    frameRate?: number
    /**
     * The video codec. Default: VP9 where this platform has an encoder for
     * it, else VP8 (every Android device has the platform's VP8 encoder;
     * desktops have both in libvpx). A codec this platform cannot encode
     * rejects with "unsupported"; the runtime never falls back on its own.
     * `Recording.codec` says which one was taken. Any other value throws.
     */
    codec?: VideoCodec
  }

  /** A recording in progress, bound to its file or its live stream. */
  export type Recording = {
    /**
     * The live form's output (absent with `to`): the WebM bytes, pulled as
     * the consumer reads. A consumer that stops reading holds the recorder
     * after a bounded backlog (frames are dropped meanwhile, never queued);
     * one that cancels ends the recording with a "network" error. Ends at
     * `stop()`.
     */
    readable?: ReadableStream<Uint8Array>
    /**
     * The codec the picture is encoded with (absent on an audio-only
     * recording). The container names it, so a player needs nothing from
     * the app.
     */
    codec?: VideoCodec
    /** Whether frames and samples are being taken: false while paused, after `stop`, and after a failure. */
    recording(): boolean
    /** Seconds of media written so far. */
    duration(): number
    /** Take nothing until `resume`; the clip has no gap for the pause. */
    pause(): void
    resume(): void
    /**
     * End the recording: the encoders flush and the file is finished (its
     * sizes and seek index written; a live stream ends), off the JS thread.
     * Resolves once the file is final; rejects with the VideoError that
     * stopped the recording early, if one did. A second call resolves at
     * once.
     */
    stop(): Promise<void>
    /**
     * The failure that stopped the recording, if one did: the file could
     * not be written ("network"), or the encoder gave up ("decode").
     * Nothing more is taken after it; `stop` still finishes the file with
     * what was written.
     */
    error(): VideoError | undefined
  }

  /**
   * Record the camera or the window, and/or the microphone, to a WebM
   * file or a live stream (VP9 or VP8 video and Opus, what `open` plays):
   * nothing crosses into JS but the live form's bytes, the taps feed the encoders
   * on their own threads; a window source is read
   * back on the raster thread after each drawn frame, asynchronously, and
   * a window at rest adds no frames (the clip holds the last one).
   * Resolves once the encoders are up and the file is open. Rejects with a
   * VideoError: "unsupported" when a source is not open (no camera streams
   * into that texture, the microphone is closed, the node is not in the
   * tree or has no box), when the microphone's rate is not one Opus takes,
   * when this build has no encoder (`Flux.capabilities` lists
   * "video-encode" where it does), and when this device has no encoder
   * for the codec asked, or none at all (`Flux.availability("video-encode")`
   * reads "unavailable" after such a call); "network" when the file cannot
   * be created. A malformed argument throws.
   */
  export function record(sources: RecordSources, options: RecordOptions): Promise<Recording>
}
