// The Models tab (C5 builds it): mount() builds its markup into its own panel, once; show() and hide()
// run when the tab opens and closes. The app's status arrives as the 'kafka:status' event on window.

export const id = 'models';
export const title = 'Models';

export function mount(panel, api) {
  void api;
  const heading = document.createElement('h2');
  heading.className = 'sr-only';
  heading.textContent = title;
  panel.append(heading);
}

export function show() {}

export function hide() {}
