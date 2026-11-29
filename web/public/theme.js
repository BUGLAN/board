/* 首帧就按主题上底色（index.html 同步加载）：主题偏好存在 localStorage，样式和脚本包还没加载时页面也不是白的。
   与 lib/platform.ts 的 setTheme、styles/tokens.css 的 --bg 一致。单独成文件是因为页面的 CSP 不允许内联脚本。
   data-scheme（default/main#757）：实际用的是深色还是浅色——手动选了就是它，跟随系统时按系统，系统切换、设置里改主题（data-theme 变）都跟着变。
   tokens.css 的深色令牌只写一段 :root[data-scheme="dark"]（不再「跟随系统」「手动深色」各写一遍）；
   不用 light-dark()：桌面端最低支持 macOS 10.15，那里的 WebView 不认它 */
(function () {
  var root = document.documentElement;
  try {
    var t = JSON.parse(localStorage.getItem('board.theme') || '"auto"');
    if (t === 'light' || t === 'dark') root.dataset.theme = t;
  } catch (e) {}
  var mq = window.matchMedia ? window.matchMedia('(prefers-color-scheme: dark)') : null;
  function apply() {
    var t = root.dataset.theme;
    var s = t === 'light' || t === 'dark' ? t : mq && mq.matches ? 'dark' : 'light';
    if (root.dataset.scheme !== s) root.dataset.scheme = s;
  }
  apply();
  if (mq && mq.addEventListener) mq.addEventListener('change', apply);
  else if (mq && mq.addListener) mq.addListener(apply);
  if (window.MutationObserver) new MutationObserver(apply).observe(root, { attributes: true, attributeFilter: ['data-theme'] });
})();
