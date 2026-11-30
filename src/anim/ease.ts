// How a value moves from one key to the next. Mirrors `ease` in rust/src/scene.rs.

export type Ease = 'linear' | 'smooth' | 'in' | 'out' | 'hold';

/**
 * Progress `t` (0..1) between two keys, shaped by the earlier key's ease: 'smooth' (slow, fast,
 * slow), 'in' (starts slow), 'out' (ends slow), 'hold' (stays at the earlier key). Unknown
 * names are linear.
 */
export function ease(name: string | undefined, t: number): number {
  t = Math.min(1, Math.max(0, t));
  switch (name) {
    case 'smooth': return t * t * (3 - 2 * t);
    case 'in': return t * t;
    case 'out': return 1 - (1 - t) * (1 - t);
    case 'hold': return 0;
    default: return t;
  }
}
