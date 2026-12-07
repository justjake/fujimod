/** Reopen a visible preview if the browser reclaimed its WebGL context. */
export function recoverPreviewContext(frame: HTMLIFrameElement): () => void {
  let canvas: HTMLCanvasElement | null = null;
  let lost = false;
  let visible = false;
  let observer: IntersectionObserver | undefined;
  let retried = false;

  function recover() {
    if (!lost || !visible || retried || document.hidden) return;
    retried = true;
    frame.contentWindow?.location.reload();
  }

  function contextLost() {
    lost = true;
    if (!observer) {
      observer = new IntersectionObserver(([entry]) => {
        visible = entry.isIntersecting;
        if (!visible) retried = false;
        recover();
      });
      observer.observe(frame);
      document.addEventListener('visibilitychange', recover);
    } else recover();
  }

  function attach() {
    canvas?.removeEventListener('webglcontextlost', contextLost);
    canvas = frame.contentDocument?.querySelector('canvas') ?? null;
    canvas?.addEventListener('webglcontextlost', contextLost);
    // A prerendered iframe may already have started before hydration.
    lost = Boolean(
      frame.contentDocument?.querySelector('#status[data-state="ready"]') &&
      canvas?.getContext('webgl')?.isContextLost(),
    );
    if (lost) contextLost();
  }

  frame.addEventListener('load', attach);
  attach();
  return () => {
    observer?.disconnect();
    canvas?.removeEventListener('webglcontextlost', contextLost);
    frame.removeEventListener('load', attach);
    document.removeEventListener('visibilitychange', recover);
  };
}
