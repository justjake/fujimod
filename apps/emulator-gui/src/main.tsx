import { render } from '@solidjs/web';
import { invoke } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import App from './App';
import type { DesktopBridge } from './launch';

function showFatal(error: unknown) {
  const text = error instanceof Error ? (error.stack ?? error.message) : String(error);
  const report = document.createElement('pre');
  report.className = 'page-error';
  report.textContent = text;
  document.body.append(report);
}

addEventListener('error', (event) => showFatal(event.error ?? event.message));
addEventListener('unhandledrejection', (event) => showFatal(event.reason));

if ('__TAURI_INTERNALS__' in window) {
  (window as Window & { fujimodDesktop?: DesktopBridge }).fujimodDesktop = {
    chooseUpdate: () => invoke('choose_update'),
    launch: (request) => invoke('launch', { request }),
    launcherCameras: () => invoke('launcher_cameras'),
    chooseSdCard: () => invoke('choose_sd_card'),
    openCamera: (request) => invoke('open_camera', { request }),
    launcherSetups: () => invoke('launcher_setups'),
    chooseSetup: () => invoke('choose_setup'),
    openSetup: (path) => invoke('open_setup', { path }),
    connect: (endpoint) => invoke('connect', { endpoint }),
    launchConnection: () => invoke('launch_connection'),
    connection: () => invoke('connection'),
    sessionTools: () => invoke('session_tools'),
    restart: () => invoke('restart'),
    revealLog: () => invoke('reveal_log'),
    log: (line) => invoke('log_line', { line }),
    pointsPerInch: () => invoke('points_per_inch'),
    screenChanges(listener) {
      const window = getCurrentWindow();
      const stops = Promise.all([window.onMoved(listener), window.onScaleChanged(listener)]);
      return () => void stops.then((all) => all.forEach((stop) => stop()));
    },
    close: () => invoke('close'),
  };
}

try {
  render(() => <App />, document.getElementById('root')!);
} catch (error) {
  showFatal(error);
}
