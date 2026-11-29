// File actions in the toolbar: Open .vox, test scenes, Save PNG. (Orbit, pan and zoom live in
// the viewport component itself.)

import type { Feature } from '../core/feature';
import FileButtons from './ui/FileButtons.svelte';
import CameraBar from './ui/CameraBar.svelte';

export const viewportFeature: Feature = {
  id: 'files',
  ui: [
    { slot: 'toolbar', component: FileButtons, order: 0 },
    // The camera's controls, under the viewport (its settings live in core.ts).
    { slot: 'rail', title: 'Camera', component: CameraBar },
  ],
};
