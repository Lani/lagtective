// Everything works without this. It makes two things nicer.

// The download for the visitor's system comes first. Phones and other systems
// get both alike. This runs before the page is shown, so that nothing moves.
const system = navigator.userAgentData?.platform ?? navigator.platform;
if (/^Win/.test(system)) {
  document.documentElement.dataset.system = "windows";
} else if (/^Linux/.test(system) && !/Android/.test(navigator.userAgent)) {
  document.documentElement.dataset.system = "linux";
}

// A button to pause the film, instead of the browser's controls, which cover
// the rows at the bottom of it.
addEventListener("DOMContentLoaded", () => {
  const film = document.querySelector(".film video");
  if (!film) return;
  const button = document.createElement("button");
  button.className = "pill";
  const show = () => (button.textContent = film.paused ? "Play" : "Pause");
  button.onclick = () => (film.paused ? film.play() : film.pause());
  film.onplay = film.onpause = show;
  film.controls = false;
  film.after(button);
  show();
});
