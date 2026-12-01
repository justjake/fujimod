import { SiteFrame } from '../../ui/SiteFrame';
import { PhotosApp } from './app';
import '../../home/site.css';

export default function PhotosFeature() {
  return (
    <SiteFrame>
      <main class="feature-page mx-auto max-w-[1180px] px-[12px] py-[16px]">
        <PhotosApp />
      </main>
    </SiteFrame>
  );
}
