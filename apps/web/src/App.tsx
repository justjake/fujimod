// First, so errors during hydration are logged.
import './error-log';
import { releasePageTag } from './patch/releases';
import { bodyAt } from './bodies/routes';
import { Errored, lazy, Loading } from 'solid-js';
import { getRequestEvent, type JSX } from '@solidjs/web';
import { isDevToolsPath } from './dev-tools/routes';
import { cameraIconsRoot, fluidKitRoot } from './docs/sdk-routes';
import { isManualPath } from './docs/manual-routes';
import { textPagePath } from './text/routes';
import { CrashPage, ErrorPage } from './error-pages/ErrorPage';
import { servedErrorStatus } from './error-pages/routes';
const ReleasePage = lazy(() => import('./releases/Page'));
const Body = lazy(() => import('./bodies/Page'));
const Home = lazy(() => import('./home/Page'));
const DevTools = lazy(() => import('./dev-tools/Page'));
const BugReport = lazy(() => import('./bug/Page'));
const Recovery = lazy(() => import('./recovery/Page'));
const Device = lazy(() => import('./device/Page'));
const ReleasePersonalNotePreview = import.meta.env.DEV
  ? lazy(() => import('./development/release-personal-note'))
  : undefined;
const CameraIcons = lazy(() => import('./docs/CameraIcons'));
const SdkDocs = lazy(() => import('./docs/Page'));
const FluidKitCompare = lazy(() => import('./docs/FluidKitCompare'));
const Manual = lazy(() => import('./docs/Manual'));
const DocsOverview = lazy(() => import('./docs/Overview'));
const DesignIndex = lazy(() => import('./docs/design/Index'));
const CustomSettingsEditor = lazy(() => import('./docs/design/custom-settings-editor/Page'));
const LayerStudy = lazy(() => import('./docs/design/custom-settings-layers/Page'));
const CompanionDesign = lazy(() => import('./docs/design/app/Page'));
const KitGallery = lazy(() => import('./docs/design/kit/Page'));
const CustomSettingsEditorFeature = lazy(() => import('./features/custom-settings-editor/Page'));
const PlaybackFeature = lazy(() => import('./features/playback/Page'));
const QrSharing = lazy(() => import('./text/QrSharing'));
const textRoutes = {
  '/safety': lazy(() => import('./text/Safety')),
  '/credits': lazy(() => import('./text/Credits')),
  '/releases': lazy(() => import('./text/Releases')),
  '/qr': QrSharing,
  '/recipe': QrSharing,
  '/settings': QrSharing,
};
/** A page that fails to render or load shows the error page instead of a blank one. */
function Guarded(props: { page: () => JSX.Element }) {
  return (
    <Errored fallback={(error) => <CrashPage error={error()} />}>
      <Loading>{props.page()}</Loading>
    </Errored>
  );
}
export default function App() {
  const path = new URL(getRequestEvent()?.request.url ?? window.location.href).pathname;
  const error = servedErrorStatus(path);
  if (error) return <ErrorPage status={error} />;
  const tag = releasePageTag(path);
  if (tag) return <Guarded page={() => <ReleasePage tag={tag} />} />;
  const body = bodyAt(path);
  if (body) return <Guarded page={() => <Body body={body} />} />;
  const textRoute = textPagePath(path);
  if (textRoute) {
    const TextPage = textRoutes[textRoute];
    return <Guarded page={() => <TextPage />} />;
  }
  if (ReleasePersonalNotePreview && path === '/__dev/release-personal-note') {
    return <Guarded page={() => <ReleasePersonalNotePreview />} />;
  }
  if (path === cameraIconsRoot || path + '/' === cameraIconsRoot) {
    return <Guarded page={() => <CameraIcons />} />;
  }
  if (
    path === '/docs/design/custom-settings-layers/' ||
    path === '/docs/design/custom-settings-layers'
  ) {
    return <Guarded page={() => <LayerStudy />} />;
  }
  if (path === '/docs/design/app/' || path === '/docs/design/app') {
    return <Guarded page={() => <CompanionDesign />} />;
  }
  const Page = isDevToolsPath(path)
    ? DevTools
    : path === '/bug/' || path === '/bug'
      ? BugReport
      : path === '/recovery/' || path === '/recovery'
        ? Recovery
        : path === '/device/' || path === '/device'
          ? Device
          : path === '/docs/' ||
              path === '/docs' ||
              path === fluidKitRoot ||
              path + '/' === fluidKitRoot
            ? DocsOverview
            : path === '/docs/design/' || path === '/docs/design'
              ? DesignIndex
              : path.startsWith('/docs/design/custom-settings-editor')
                ? CustomSettingsEditor
                : path === '/docs/design/kit/' || path === '/docs/design/kit'
                  ? KitGallery
                  : path === '/features/custom-settings-editor/' ||
                      path === '/features/custom-settings-editor'
                    ? CustomSettingsEditorFeature
                    : path === '/features/playback/' || path === '/features/playback'
                      ? PlaybackFeature
                      : path.startsWith(fluidKitRoot)
                        ? FluidKitCompare
                        : path.startsWith('/docs/sdk/')
                          ? SdkDocs
                          : isManualPath(path)
                            ? Manual
                            : path === '/'
                              ? Home
                              : undefined;
  return Page ? <Guarded page={() => <Page />} /> : <ErrorPage status={404} />;
}
