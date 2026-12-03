import { mount } from 'svelte';
import 'uplot/dist/uPlot.min.css';
import './app.css';
import App from './App.svelte';
import { applyTheme, resolveInitialTheme } from './lib/themes';

// Apply the saved theme before first paint so there is no flash of the
// default theme on reload.
applyTheme(resolveInitialTheme());

if ('serviceWorker' in navigator && import.meta.env.PROD) {
  navigator.serviceWorker.register('/sw.js').catch(() => {});
}

mount(App, {
  target: document.getElementById('app')!
});
