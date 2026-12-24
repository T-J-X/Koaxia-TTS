// The BY TJX burst: 0.26 s every 3.77 s. A one-shot CSS animation a timer starts, so nothing runs between them, nor
// while the window cannot be seen (the page stops it), nor with reduced motion.

const EVERY = 3770;
const FIRST = 3300;
const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
let timer = 0;

export function startBurst() {
  stopBurst();
  if (reducedMotion.matches) return;
  const logo = document.querySelector('.tjx-logo');
  const run = () => {
    logo.classList.remove('is-pulsing');
    void logo.offsetWidth;
    logo.classList.add('is-pulsing');
    timer = setTimeout(run, EVERY);
  };
  timer = setTimeout(run, FIRST);
}

export function stopBurst() {
  clearTimeout(timer);
  document.querySelector('.tjx-logo').classList.remove('is-pulsing');
}
