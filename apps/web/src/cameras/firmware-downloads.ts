import downloads from '../../../../configurations/firmware-downloads.json' with { type: 'json' };

// Direct update links from the TousLesDrivers Fujifilm release listings.
export const firmwareDownloads: Readonly<Partial<Record<string, string>>> = downloads.updates;
