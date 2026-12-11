/**
 * Synthesizes a live video track from an off-screen canvas, for development on
 * machines with no camera (the iOS Simulator exposes none). Never used in
 * release builds: the call site is gated on `import.meta.env.DEV`.
 *
 * `MediaStreamTrack.stop()` does not fire `ended`, so the drawing interval is
 * cleared by wrapping `stop()` itself. Calling it more than once is harmless.
 */
export function createFakeVideoTrack(
  label: string,
  doc: Pick<Document, 'createElement'> = document
): MediaStreamTrack {
  const canvas = doc.createElement('canvas');
  canvas.width = 640;
  canvas.height = 480;
  const ctx = canvas.getContext('2d');

  const draw = () => {
    if (!ctx) return;
    ctx.fillStyle = '#111827';
    ctx.fillRect(0, 0, canvas.width, canvas.height);
    ctx.fillStyle = '#f9fafb';
    ctx.font = '32px sans-serif';
    ctx.textAlign = 'center';
    ctx.fillText(label, canvas.width / 2, canvas.height / 2 - 16);
    ctx.font = '24px monospace';
    ctx.fillText(new Date().toLocaleTimeString(), canvas.width / 2, canvas.height / 2 + 28);
  };

  // Draw before capturing so the first frame is not blank.
  draw();
  const interval = setInterval(draw, 100);

  const track = canvas.captureStream(10).getVideoTracks()[0];
  const originalStop = track.stop.bind(track);
  track.stop = () => {
    clearInterval(interval);
    originalStop();
  };
  return track;
}
