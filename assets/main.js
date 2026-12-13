// Elapse website: language switch, download button per OS, scroll effects. No cookies, no requests.
(function () {
  var html = document.documentElement;
  var REL = "https://github.com/zqqqqx/elapse/releases/latest/download/";

  // ---- language
  function setLang(l) {
    html.lang = l;
    html.dataset.lang = l;
    try { localStorage.setItem("lang", l); } catch (e) {}
    document.querySelectorAll("[data-set-lang]").forEach(function (b) {
      b.setAttribute("aria-pressed", String(b.dataset.setLang === l));
    });
  }
  document.querySelectorAll("[data-set-lang]").forEach(function (b) {
    b.addEventListener("click", function () { setLang(b.dataset.setLang); });
  });
  setLang(html.dataset.lang);

  // ---- download button for the visitor's system
  var ua = navigator.userAgent || "";
  var plat = (navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || "";
  var mobile = /Android|iPhone|iPad|iPod/i.test(ua) || (/Mac/.test(plat) && navigator.maxTouchPoints > 1);
  var os = mobile ? "mobile" : /Mac/i.test(plat) ? "mac" : /Linux|X11/i.test(plat) ? "linux" : "win";
  var DL = {
    mac: [REL + "Elapse-macos-arm64-app.zip", "Download for Mac", "Für Mac laden"],
    linux: [REL + "elapse-linux-x64.zip", "Download for Linux", "Für Linux laden"]
  };
  if (DL[os]) {
    document.querySelectorAll('[data-dl="primary"]').forEach(function (a) {
      a.href = DL[os][0];
      a.querySelector("[data-dl-label]").innerHTML =
        '<span lang="en">' + DL[os][1] + '</span><span lang="de">' + DL[os][2] + "</span>";
    });
  }
  if (mobile) html.classList.add("is-mobile");

  var share = document.querySelector("[data-share]");
  if (share) share.addEventListener("click", function () {
    var url = location.href.split("#")[0];
    if (navigator.share) {
      navigator.share({ title: "Elapse", url: url }).catch(function () {});
    } else if (navigator.clipboard) {
      navigator.clipboard.writeText(url).then(function () {
        share.innerHTML = '<span lang="en">Link copied</span><span lang="de">Link kopiert</span>';
      });
    }
  });

  // ---- nav border after scrolling
  var nav = document.getElementById("nav");
  var shot = document.querySelector(".shot .frame");
  var still = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  var ticking = false;
  function onScroll() {
    ticking = false;
    nav.classList.toggle("scrolled", window.scrollY > 8);
    if (shot && !still) {
      // the product shot lies tilted back and straightens as it scrolls into view
      var r = shot.getBoundingClientRect();
      var p = Math.min(1, Math.max(0, (window.innerHeight - r.top) / (window.innerHeight * 0.7)));
      shot.style.setProperty("--tilt", (1 - p).toFixed(3));
    }
  }
  window.addEventListener("scroll", function () {
    if (!ticking) { ticking = true; requestAnimationFrame(onScroll); }
  }, { passive: true });
  onScroll();

  // ---- reveal on scroll, and loops only play while visible
  if ("IntersectionObserver" in window) {
    var io = new IntersectionObserver(function (es) {
      es.forEach(function (e) {
        if (e.isIntersecting) { e.target.classList.add("in"); io.unobserve(e.target); }
      });
    }, { rootMargin: "0px 0px -8% 0px" });
    document.querySelectorAll(".reveal").forEach(function (el) { io.observe(el); });

    var vo = new IntersectionObserver(function (es) {
      es.forEach(function (e) {
        if (still) return;
        if (e.isIntersecting) e.target.play().catch(function () {});
        else e.target.pause();
      });
    });
    document.querySelectorAll("video").forEach(function (v) { vo.observe(v); });
  } else {
    document.querySelectorAll(".reveal").forEach(function (el) { el.classList.add("in"); });
  }
  if (still) document.querySelectorAll("video").forEach(function (v) { v.removeAttribute("autoplay"); v.pause(); });
})();
