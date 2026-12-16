export type RunEngine = 'unicorn' | 'hypervisor';
export interface LaunchRequest {
  /** Catalog body identity. */
  body: string;
  /** A version, a firmware identity or `none`; the body's newest when omitted. */
  firmware?: string;
  update: string;
  engine?: RunEngine;
  endpoint?: string;
}
export type BootChoice = 'stock' | 'sd-card' | 'autostart';
export interface LauncherCamera {
  firmware: string;
  body: string;
  model: string;
  version: string;
}
/** A camera setup the launcher lists: a camera description in the library's `setups` folder. */
export interface LauncherSetup {
  path: string;
  name: string;
  body: string;
}
export interface OpenCameraRequest {
  body: string;
  firmware: string;
  boot: BootChoice;
  sdCard?: string;
  skipBootCache?: boolean;
}
export interface LaunchedCamera {
  id: string;
  configuration: string;
  body: string;
  model: string;
  firmware: string;
  endpoint: string;
}
/** What the process that started the window offers. */
export interface SessionTools {
  /** Restart runs the session's command again: a fresh camera from the same files. */
  restartable: boolean;
  /** The session log, which records everything the run prints. */
  log?: string;
}
export interface DesktopBridge {
  chooseUpdate(): Promise<string | undefined>;
  launch(request: LaunchRequest): Promise<LaunchedCamera>;
  launcherCameras(): Promise<LauncherCamera[]>;
  chooseSdCard(): Promise<string | undefined>;
  openCamera(request: OpenCameraRequest): Promise<LaunchedCamera>;
  launcherSetups(): Promise<LauncherSetup[]>;
  chooseSetup(): Promise<string | undefined>;
  openSetup(path: string): Promise<LaunchedCamera>;
  connect(endpoint: string): Promise<LaunchedCamera>;
  launchConnection(): Promise<LaunchRequest | undefined>;
  connection(): Promise<string | undefined>;
  sessionTools(): Promise<SessionTools>;
  restart(): Promise<void>;
  revealLog(): Promise<void>;
  /** Write a line to the session log. */
  log(line: string): Promise<void>;
  /** Screen points per physical inch where the window is, if the system knows. */
  pointsPerInch(): Promise<number | null>;
  /** Call `listener` when the window moves or changes scale; returns the unsubscribe. */
  screenChanges(listener: () => void): () => void;
  close(): Promise<void>;
}
