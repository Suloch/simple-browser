// Collect link-hint candidates for the focused pane (spec §7.4).
//
// Returns a JSON string: [{ index, rect: {x,y,w,h}, kind, href? }]
// The element handles are stored in window.__sbHints for activation.
(() => {
  const selector = [
    'a[href]',
    'area[href]',
    'button',
    'input:not([type=hidden])',
    'textarea',
    'select',
    'summary',
    '[onclick]',
    '[role=button]',
    '[role=link]',
    '[contenteditable]',
    '[tabindex]:not([tabindex="-1"])',
  ].join(',');

  const isEditable = (element) => {
    const tag = element.tagName;
    if (tag === 'TEXTAREA' || tag === 'SELECT') return true;
    if (element.isContentEditable) return true;
    if (tag === 'INPUT') {
      const type = (element.getAttribute('type') || 'text').toLowerCase();
      return ['text', 'search', 'email', 'url', 'tel', 'password', 'number',
              'date', 'datetime-local', 'month', 'week', 'time'].indexOf(type) !== -1;
    }
    return false;
  };

  const elements = [];
  const hints = [];

  for (const element of Array.from(document.querySelectorAll(selector))) {
    const rect = element.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) continue;

    const style = getComputedStyle(element);
    if (style.visibility === 'hidden' || style.display === 'none') continue;

    // Must intersect the viewport.
    if (rect.bottom <= 0 || rect.right <= 0) continue;
    if (rect.top >= innerHeight || rect.left >= innerWidth) continue;

    const tag = element.tagName;
    const isLink = tag === 'A' || tag === 'AREA';
    const kind = isLink ? 'link' : (isEditable(element) ? 'input' : 'other');

    const index = hints.length;
    elements.push(element);
    hints.push({
      index: index,
      rect: { x: rect.left, y: rect.top, w: rect.width, h: rect.height },
      kind: kind,
      href: isLink ? element.href : undefined,
    });
  }

  window.__sbHints = elements;
  return JSON.stringify(hints);
})()
