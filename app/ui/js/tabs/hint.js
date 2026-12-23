// Text that may not fit its place. A line cut short (an ellipsis) or a short form of something longer keeps the
// whole of it in the frame's hint (js/main.js shows an element's title on hover and on keyboard focus), so such
// text takes the keyboard too; text that is all there takes neither a hint nor a tab stop.

/** Gives `node` the hint `whole` when its text is cut short or says less than `whole`. Call it after its text or
 *  its place changed, with the tab open (a hidden node has no size: it counts as not cut). */
export function hint(node, whole = node.textContent) {
  const cut = node.scrollWidth > node.clientWidth + 1 || node.scrollHeight > node.clientHeight + 1;
  if (whole && (cut || whole !== node.textContent)) {
    if (node.dataset.tip !== whole && node.title !== whole) node.title = whole;
    if (node.tabIndex !== 0) node.tabIndex = 0;
    return;
  }
  if (node.title) node.removeAttribute('title');
  if (node.dataset.tip) {
    delete node.dataset.tip;
    node.removeAttribute('aria-description');
  }
  // (Left alone while the keyboard is on it: taking the tab stop away would drop the keyboard to the page.)
  if (node.hasAttribute('tabindex') && node !== document.activeElement) node.removeAttribute('tabindex');
}
