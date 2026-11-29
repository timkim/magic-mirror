// The interface's one accent is the voxel colour you're holding: picking a palette swatch re-tints
// the active tool, sliders, switches, focus rings and the Model/Render switch. Colours too close
// to the background to read (near-black in the dark theme, near-white in the light one) are
// lifted or deepened just enough to stay visible.

import { get } from 'svelte/store';
import { mode } from 'mode-watcher';
import type { App } from '../app';

const lum = ([r, g, b]: number[]) => {
  const f = (c: number) => ((c /= 255) <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
  return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b);
};
const mix = (a: number[], b: number[], t: number) => a.map((v, i) => Math.round(v + (b[i] - v) * t));
const contrast = (a: number[], b: number[]) => {
  const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
};

/** An accent from a palette colour that reads on the given background. */
export function accentFor(rgb: number[], dark: boolean): { live: string; ink: string } {
  const bg = dark ? [29, 30, 34] : [238, 239, 241];
  const toward = dark ? [255, 255, 255] : [0, 0, 0];
  let c = rgb;
  for (let t = 0.1; contrast(c, bg) < 3 && t <= 1; t += 0.1) c = mix(rgb, toward, t);
  const ink = lum(c) > 0.4 ? '#141518' : '#ffffff';
  return { live: `rgb(${c.join(' ')})`, ink };
}

export function startLiveAccent(app: App) {
  const root = document.documentElement;
  const update = () => {
    const file = get(app.scene)?.file;
    const i = get(app.editor.color);
    const dark = mode.current !== 'light';
    if (!file) {
      root.style.removeProperty('--live');
      root.style.removeProperty('--live-ink');
      return;
    }
    const p = file.palette;
    const { live, ink } = accentFor([p[i * 4], p[i * 4 + 1], p[i * 4 + 2]], dark);
    root.style.setProperty('--live', live);
    root.style.setProperty('--live-ink', ink);
  };
  const offs = [app.scene.subscribe(update), app.editor.color.subscribe(update), app.history.state.subscribe(update)];
  const mo = new MutationObserver(update);
  mo.observe(root, { attributes: true, attributeFilter: ['class'] });
  return () => {
    offs.forEach((f) => f());
    mo.disconnect();
  };
}
