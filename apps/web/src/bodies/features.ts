import { catalog } from '../home/catalog';
import { manualPagePath } from '../docs/manual-routes';
import { releaseNoteFeature } from '../docs/manual-data';
import { stepPassed, type FirmwareProgress } from '../ui/camera-progress';

// Most feature IDs are the mod name with underscores. These docs use a distinct ID.
const owners: Readonly<Partial<Record<string, string>>> = {
  hdmi_output: 'hdmi-rec',
  build_overlay: 'fujimod',
  updates: 'ota-update',
  menu_theme: 'focalized-ui',
  date_card_name: 'sd-volume-name',
  usb_debugging: 'usb-debug',
  unlocked_controls: 'controls',
  film_simulation: 'film-sims',
  highlight_metering: 'highlight-meter',
  boot_confirmation: 'sd-boot-v2-runtime',
  autofocus: 'af',
  bug_reports: 'bug-report',
  bootloader_install: 'sd-boot-v2-stage1-internal-flash-install',
};
const chapterOnly: Readonly<Partial<Record<string, string>>> = {
  menu_tap: 'touch-screen-setting',
  overlay_opacity: 'hud-layout',
};
export const features = catalog.features.map((feature) => {
  const link = releaseNoteFeature(feature.id);
  const page = link?.page ?? chapterOnly[feature.id];
  return {
    ...feature,
    mod: owners[feature.id] ?? feature.id.replaceAll('_', '-'),
    href: page ? manualPagePath(page) + (link?.anchor ? '#' + link.anchor : '') : undefined,
  };
});
export function bodyFeatures(released: readonly string[], progress?: FirmwareProgress) {
  const built = new Set(
    progress?.tracks.flatMap((t) =>
      t.steps
        .filter((s) => s.id.startsWith('mod-build/') && stepPassed(s))
        .map((s) => s.id.slice('mod-build/'.length)),
    ),
  );
  return features
    .filter((f) => f.href)
    .flatMap((feature) => {
      if (released.includes(feature.mod)) return [{ ...feature, released: true }];
      if (built.has(feature.mod) || progress?.mods[feature.mod] === 'pass')
        return [{ ...feature, released: false }];
      return [];
    });
}
