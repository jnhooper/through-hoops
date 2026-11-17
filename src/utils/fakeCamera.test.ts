import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createFakeVideoTrack } from './fakeCamera';

function fakeDocument() {
  const fills: string[] = [];
  const ctx = {
    fillStyle: '',
    font: '',
    textAlign: '',
    fillRect: vi.fn(),
    fillText: vi.fn((text: string) => fills.push(text)),
  };
  const originalStop = vi.fn();
  const track = { stop: originalStop } as unknown as MediaStreamTrack;
  const canvas = {
    width: 0,
    height: 0,
    getContext: () => ctx,
    captureStream: vi.fn(() => ({ getVideoTracks: () => [track] })),
  };
  const doc = { createElement: () => canvas } as unknown as Document;
  return { doc, ctx, canvas, track, originalStop };
}

describe('createFakeVideoTrack', () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it('sizes the canvas, captures at 10 fps and draws a first frame immediately', () => {
    const { doc, canvas, ctx } = fakeDocument();
    createFakeVideoTrack('label', doc);
    expect(canvas.width).toBe(640);
    expect(canvas.height).toBe(480);
    expect(canvas.captureStream).toHaveBeenCalledWith(10);
    expect(ctx.fillText).toHaveBeenCalledWith('label', expect.any(Number), expect.any(Number));
  });

  it('keeps redrawing until stop() is called, then stops drawing', () => {
    const { doc, ctx, track, originalStop } = fakeDocument();
    createFakeVideoTrack('label', doc);

    const before = ctx.fillRect.mock.calls.length;
    vi.advanceTimersByTime(1000);
    expect(ctx.fillRect.mock.calls.length).toBeGreaterThan(before);

    track.stop();
    expect(originalStop).toHaveBeenCalledTimes(1);

    const afterStop = ctx.fillRect.mock.calls.length;
    vi.advanceTimersByTime(1000);
    expect(ctx.fillRect.mock.calls.length).toBe(afterStop);
    expect(vi.getTimerCount()).toBe(0);
  });

  it('tolerates stop() being called twice', () => {
    const { doc, track } = fakeDocument();
    createFakeVideoTrack('label', doc);
    track.stop();
    expect(() => track.stop()).not.toThrow();
    expect(vi.getTimerCount()).toBe(0);
  });
});
