// Native `title` tooltips appear after about a second and the delay cannot be
// changed, so hover hints use this action instead: `use:tooltip={'Text'}`.

const SHOW_DELAY_MS = 250;
/// After a tooltip was visible, neighbours show at once while the pointer moves along a toolbar.
const WARM_MS = 600;
const GAP = 6;
const MARGIN = 4;

let el: HTMLDivElement | null = null;
let showTimer: ReturnType<typeof setTimeout> | undefined;
let lastHiddenAt = 0;
let visible = false;
/** The anchor whose tooltip is shown or pending; only it may hide the tooltip. */
let owner: HTMLElement | null = null;

function bubble(): HTMLDivElement {
  if (!el) {
    el = document.createElement('div');
    el.className = 'app-tooltip';
    el.setAttribute('role', 'tooltip');
    document.body.appendChild(el);
  }
  return el;
}

function place(anchor: HTMLElement, tip: HTMLDivElement) {
  const a = anchor.getBoundingClientRect();
  const t = tip.getBoundingClientRect();
  const vw = document.documentElement.clientWidth;
  const vh = document.documentElement.clientHeight;
  // Above by default: row actions sit at the bottom of their row.
  let top = a.top - t.height - GAP;
  if (top < MARGIN) top = a.bottom + GAP;
  top = Math.min(top, vh - t.height - MARGIN);
  let left = a.left + a.width / 2 - t.width / 2;
  left = Math.max(MARGIN, Math.min(left, vw - t.width - MARGIN));
  tip.style.transform = `translate(${Math.round(left)}px, ${Math.round(top)}px)`;
}

function show(anchor: HTMLElement, text: string) {
  owner = anchor;
  const tip = bubble();
  tip.textContent = text;
  tip.style.visibility = 'hidden';
  tip.style.display = 'block';
  place(anchor, tip);
  tip.style.visibility = 'visible';
  visible = true;
}

function hide() {
  owner = null;
  clearTimeout(showTimer);
  if (visible && el) {
    el.style.display = 'none';
    visible = false;
    lastHiddenAt = Date.now();
  }
}

export function tooltip(node: HTMLElement, text: string | null | undefined) {
  let current = text ?? '';

  const enter = () => {
    if (!current) return;
    clearTimeout(showTimer);
    const warm = visible || Date.now() - lastHiddenAt < WARM_MS;
    owner = node;
    if (warm) show(node, current);
    else showTimer = setTimeout(() => show(node, current), SHOW_DELAY_MS);
  };

  node.addEventListener('pointerenter', enter);
  node.addEventListener('pointerleave', hide);
  node.addEventListener('pointerdown', hide);

  return {
    update(next: string | null | undefined) {
      current = next ?? '';
    },
    destroy() {
      node.removeEventListener('pointerenter', enter);
      node.removeEventListener('pointerleave', hide);
      node.removeEventListener('pointerdown', hide);
      // Rows re-render often; another row going away must not close this tooltip.
      if (owner === node) hide();
    },
  };
}

// A tooltip whose anchor scrolls or disappears would float in the wrong place.
if (typeof window !== 'undefined') {
  window.addEventListener('scroll', hide, true);
  window.addEventListener('blur', hide);
}
