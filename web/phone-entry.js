(() => {
  // Phone identity keeps landscape phones in Vimmers without redirecting narrow desktop windows.
  const phone = navigator.userAgentData?.mobile
    ?? /iPhone|iPod|Android.*Mobile|Windows Phone/i.test(navigator.userAgent);
  if (!phone) return;
  document.documentElement.setAttribute('data-phone', '');
  if (document.currentScript.hasAttribute('data-phone-redirect')) location.replace('https://vimmers.dev/');
})();
