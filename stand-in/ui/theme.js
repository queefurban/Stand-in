// Select the UI palette before style.css paints. Theme never mutates avatar materials or lighting.
(() => {
  'use strict';
  const key = 'standin_ui_theme_v1';
  const choices = ['system', 'light', 'dark'];
  const valid = value => choices.includes(value);
  const light = typeof matchMedia === 'function' ? matchMedia('(prefers-color-scheme: light)') : null;
  let choice = 'dark';
  try {
    // Stand-In starts on a different loopback port each time. Unlike localStorage,
    // this host-only cookie follows those ports. It contains only the UI palette.
    const saved = document.cookie.split(';').map(s => s.trim()).find(s => s.startsWith(key + '='));
    const value = saved && saved.slice(key.length + 1);
    if (valid(value)) choice = value;
    else { const fallback = localStorage.getItem(key); if (valid(fallback)) choice = fallback; }
  } catch { /* Storage is optional; the selector still works for this session. */ }
  function apply() {
    document.documentElement.dataset.theme = choice === 'system' ? (light?.matches ? 'light' : 'dark') : choice;
    const control = document.getElementById('themeMode');
    if (control) control.value = choice;
  }
  apply();
  if (light?.addEventListener) light.addEventListener('change', apply);
  else light?.addListener(apply);
  addEventListener('storage', event => {
    if (event.key === key && valid(event.newValue)) { choice = event.newValue; apply(); }
  });
  function bind() {
    const control = document.getElementById('themeMode');
    if (!control) return;
    control.value = choice;
    control.addEventListener('change', () => {
      if (!valid(control.value)) return;
      choice = control.value;
      apply();
      try { document.cookie = key + '=' + choice + '; Path=/; Max-Age=31536000; SameSite=Strict'; } catch {}
      try { localStorage.setItem(key, choice); } catch {}
    });
  }
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', bind, { once: true });
  else bind();
})();
