// Overview/main-view swipe navigation handlers (Phase 2.2 split
// from App.svelte; logic moved verbatim).
import { stepMainView, stepPhonePage, swipeStep, type PhonePage, type View } from './mobileNav';

export function createSwipeHandlers(deps: {
  isMenuOpen: () => boolean;
  getActiveView: () => View;
  getPhonePage: () => PhonePage;
  setPhonePage: (page: PhonePage) => void;
  goView: (view: View) => void;
}): { onTouchStart: (e: TouchEvent) => void; onTouchEnd: (e: TouchEvent) => void } {
  let swipeX: number | null = null;
  let swipeY: number | null = null;
  let swipeSkip = false;
  function onTouchStart(e: TouchEvent) {
    if (e.touches.length !== 1) {
      swipeX = null;
      return;
    }
    const t = e.touches[0];
    swipeX = t.clientX;
    swipeY = t.clientY;
    swipeSkip = !!(
      e.target &&
      (e.target as Element).closest &&
      (e.target as Element).closest('input, select, textarea, .switch, .chart-box')
    );
  }
  function onTouchEnd(e: TouchEvent) {
    if (swipeX === null || swipeY === null || swipeSkip) {
      swipeX = null;
      return;
    }
    if (deps.isMenuOpen() || !window.matchMedia('(max-width: 900px)').matches) {
      swipeX = null;
      return;
    }
    const t = e.changedTouches[0];
    const dir = swipeStep(t.clientX - swipeX, t.clientY - swipeY);
    swipeX = null;
    if (dir === 0) return;
    if (deps.getActiveView() === 'overview') {
      deps.setPhonePage(stepPhonePage(deps.getPhonePage(), dir));
    } else {
      const nv = stepMainView(deps.getActiveView(), dir);
      if (nv !== deps.getActiveView()) deps.goView(nv);
    }
  }
  return { onTouchStart, onTouchEnd };
}
