import { artwork, cut, groups, intro, outro, type Group } from './reel-direction';
import { featureMedia, reelMedia } from './feature-media';

const root = '/artifacts/docs/';

function halationSamples() {
  const photos = featureMedia()('halation_strength_item')?.photos;
  const off = photos?.find((photo) => photo.label === 'OFF');
  const ultra = photos?.find((photo) => photo.label.startsWith('ULTRA ·'));
  return off && ultra ? [root + off.image, root + ultra.image] : [];
}

/** One visible reel, one decoder. While the clip plays, the media clock
 * drives the graphics too, so buffering cannot advance past the result. */
export function player(
  canvas: HTMLCanvasElement,
  video: HTMLVideoElement,
  progress: HTMLElement,
  selection: (group: Group) => void,
  playback: (playing: boolean) => void,
) {
  const c = canvas.getContext('2d')!;
  const motion = matchMedia('(prefers-reduced-motion: reduce)');
  let visible = false;
  let playing = !motion.matches;
  let frame = 0;
  let previous = 0;
  let elapsed = 0;
  let group: Group;
  let graphics: ReturnType<typeof artwork> | undefined;
  let clip: ReturnType<typeof cut>;
  let ready = false;

  const clipLength = () => (clip ? (clip.end - clip.start) / clip.rate : 0);
  const finished = () => elapsed >= intro + clipLength() + outro;

  function draw() {
    const duration = clipLength();
    const end = intro + duration;
    progress.style.transform = `scaleX(${elapsed / (end + outro)})`;
    if (!ready || !graphics) return;
    const ending = elapsed >= intro + duration / 2;
    const alpha = Math.min(1, (elapsed - intro) / 0.4, (end - elapsed) / 0.4);
    const footage = alpha > 0 && video.readyState >= 2;
    if (alpha > 0 && !footage) return;
    if (alpha < 1) graphics.draw(c, ending ? Math.max(0, elapsed - end) : elapsed, ending);
    if (footage) {
      c.globalAlpha = alpha;
      c.drawImage(video, 0, 0, 1200, 800);
      c.globalAlpha = 1;
    }
  }

  function tick(now: number) {
    frame = 0;
    const delta = previous ? Math.min(0.1, (now - previous) / 1000) : 0;
    previous = now;
    if (elapsed < intro) elapsed = Math.min(intro, elapsed + delta);
    else if (clip && elapsed < intro + clipLength()) {
      if (!video.seeking) {
        if (video.currentTime >= clip.end - 0.025 || video.ended) {
          video.pause();
          elapsed = intro + clipLength();
        } else {
          if (video.paused)
            void video.play().catch((error) => {
              if (error.name !== 'AbortError') pause();
            });
          elapsed = intro + Math.max(0, (video.currentTime - clip.start) / clip.rate);
        }
      }
    } else elapsed += delta;
    if (finished()) {
      if (motion.matches) {
        pause();
        return;
      }
      select(groups[(groups.indexOf(group) + 1) % groups.length]);
      return;
    }
    draw();
    frame = requestAnimationFrame(tick);
  }

  function sync() {
    cancelAnimationFrame(frame);
    previous = 0;
    if (playing && visible && ready && !document.hidden) frame = requestAnimationFrame(tick);
    else video.pause();
    playback(playing);
  }
  function pause() {
    playing = false;
    sync();
  }
  function select(next: Group) {
    group = next;
    selection(group);
    const media = reelMedia(group);
    clip = media && cut(group, media);
    elapsed = 0;
    video.pause();
    if (media && clip) {
      video.src = root + media.video;
      video.playbackRate = clip.rate;
      video.currentTime = clip.start;
    }
    ready = false;
    const art = artwork(group, halationSamples());
    graphics = art;
    void art.ready.then(() => {
      if (graphics !== art) return;
      ready = true;
      draw();
      sync();
    });
    sync();
  }
  function skip() {
    clip = undefined;
    elapsed = Math.min(elapsed, intro);
  }
  function fragment() {
    const id = groups.find((name) => location.hash === '#reel-' + name);
    if (id) select(id);
    else if (!group) select(groups[0]);
  }
  const observer = new IntersectionObserver(
    ([entry]) => {
      visible = entry.intersectionRatio >= 0.25;
      sync();
    },
    { threshold: 0.25 },
  );
  observer.observe(canvas);
  document.addEventListener('visibilitychange', sync);
  window.addEventListener('hashchange', fragment);
  video.addEventListener('error', skip);
  motion.addEventListener('change', pause);
  fragment();
  return {
    choose(id: Group) {
      playing = true;
      select(id);
      if (canvas.getBoundingClientRect().top < 0)
        canvas.scrollIntoView({ block: 'start', behavior: motion.matches ? 'instant' : 'smooth' });
    },
    toggle() {
      playing = !playing;
      if (playing && finished()) select(group);
      else sync();
    },
    dispose() {
      graphics = undefined;
      ready = false;
      playing = false;
      observer.disconnect();
      document.removeEventListener('visibilitychange', sync);
      window.removeEventListener('hashchange', fragment);
      video.removeEventListener('error', skip);
      motion.removeEventListener('change', pause);
      cancelAnimationFrame(frame);
      video.pause();
    },
  };
}
