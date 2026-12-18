import { cut, groups, type Group, type Cut } from './reel-direction';
import { reelMedia } from './feature-media';

const root = '/artifacts/docs/';

/** Play inline, including on iOS. There is no separate intro clock or delayed
 * play call. A tap can start the selected video within its user gesture. */
export function player(
  video: HTMLVideoElement,
  progress: HTMLElement,
  dial: HTMLElement,
  selection: (group: Group) => void,
  playback: (playing: boolean) => void,
  caption: (label: string) => void,
) {
  const motion = matchMedia('(prefers-reduced-motion: reduce)');
  let visible = false;
  let requested = !motion.matches;
  let group: Group;
  let clip: Cut | undefined;
  let frame = 0;
  let attempt = 0;
  let lastTitle = '';

  function draw() {
    if (!clip) return;
    const time = Math.max(clip.start, video.currentTime);
    const angle = clip.angle?.(time);
    dial.hidden = angle === undefined;
    if (angle !== undefined) dial.style.setProperty('--exposure-angle', angle + 'deg');
    const title = clip.title(time);
    if (title !== lastTitle) {
      lastTitle = title;
      caption(title);
    }
    progress.style.transform =
      'scaleX(' + Math.min(1, (time - clip.start) / (clip.end - clip.start)) + ')';
  }
  function tick() {
    cancelAnimationFrame(frame);
    draw();
    if (!clip || !requested || !visible || document.hidden) return;
    if (video.ended || video.currentTime >= clip.end - 0.025) {
      if (motion.matches) pause();
      else select(groups[(groups.indexOf(group) + 1) % groups.length]);
    } else if (!video.paused) frame = requestAnimationFrame(tick);
  }
  function paused() {
    if (!video.paused) return;
    cancelAnimationFrame(frame);
    playback(false);
  }
  function pause() {
    requested = false;
    attempt++;
    video.pause();
    paused();
  }
  function start() {
    if (!clip) return;
    const current = ++attempt;
    video.muted = true;
    video.playbackRate = clip.rate;
    void video.play().catch(() => {
      if (attempt === current) pause();
    });
  }
  function playing() {
    if (video.paused) return;
    playback(true);
    tick();
  }
  function sync() {
    if (!requested || !visible || document.hidden) {
      attempt++;
      video.pause();
      paused();
    } else start();
  }
  function locate() {
    if (!clip) return;
    video.playbackRate = clip.rate;
    if (video.currentTime < clip.start) video.currentTime = clip.start;
    draw();
  }
  function select(next: Group, gesture = false) {
    group = next;
    selection(group);
    const media = reelMedia(group);
    clip = media && cut(group, media);
    attempt++;
    video.pause();
    paused();
    if (!media || !clip) {
      video.removeAttribute('src');
      video.load();
      video.removeAttribute('poster');
      progress.style.transform = 'scaleX(0)';
      lastTitle = '';
      dial.hidden = true;
      caption('');
      return;
    }
    video.poster = root + media.still;
    video.src = root + media.video;
    video.defaultPlaybackRate = clip.rate;
    video.currentTime = clip.start;
    draw();
    if (gesture) start();
    else sync();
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
  observer.observe(video);
  video.addEventListener('loadedmetadata', locate);
  video.addEventListener('seeked', draw);
  video.addEventListener('playing', playing);
  video.addEventListener('pause', paused);
  video.addEventListener('ended', tick);
  video.addEventListener('error', pause);
  document.addEventListener('visibilitychange', sync);
  window.addEventListener('hashchange', fragment);
  motion.addEventListener('change', pause);
  fragment();
  return {
    choose(id: Group) {
      requested = true;
      select(id, true);
      if (video.getBoundingClientRect().top < 0)
        video.scrollIntoView({ block: 'start', behavior: motion.matches ? 'instant' : 'smooth' });
    },
    toggle() {
      if (!video.paused) {
        pause();
        return;
      }
      requested = true;
      if (video.error || (clip && video.currentTime >= clip.end - 0.025)) select(group, true);
      else start();
    },
    dispose() {
      observer.disconnect();
      video.removeEventListener('loadedmetadata', locate);
      video.removeEventListener('seeked', draw);
      video.removeEventListener('playing', playing);
      video.removeEventListener('pause', paused);
      video.removeEventListener('ended', tick);
      video.removeEventListener('error', pause);
      document.removeEventListener('visibilitychange', sync);
      window.removeEventListener('hashchange', fragment);
      motion.removeEventListener('change', pause);
      pause();
    },
  };
}
