import { SiteFrame } from '../../ui/SiteFrame';
import { PlaybackDemo } from './PlaybackDemo';
import '../../home/site.css';

export default function PlaybackFeature() {
  return (
    <SiteFrame>
      <main class="feature-page playback-page">
        <PlaybackDemo />
      </main>
    </SiteFrame>
  );
}
