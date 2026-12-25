// The moving parts of the theme. Pages read the same without them.
(() => {
    const still = matchMedia('(prefers-reduced-motion: reduce)').matches;

    // The Introduction gets the landing page's live scene over its still; it stops drawing
    // while scrolled out of view (site/afterhours/forest.js).
    if (document.documentElement.dataset.section === 'introduction' && !still) {
        const frame = document.createElement('iframe');
        frame.src = `${path_to_root}afterhours/?hollow&bg&focus=66`;
        frame.tabIndex = -1;
        frame.addEventListener('load', () => {
            if (frame.contentWindow.renderFrame) frame.classList.add('ready');
        });
        document.querySelector('.scene').append(frame);
    }

    // The hauler in the header carries its crate as far along the trail as you are down the
    // page: a frame of its stride for every two pixels, so its feet do not slide.
    const trail = document.querySelector('.trail');
    const hauler = trail.querySelector('.hauler');
    const FRAMES = 12;
    let at = 0;
    function walk() {
        const page = document.scrollingElement;
        const room = page.scrollHeight - page.clientHeight;
        const way = trail.clientWidth - hauler.offsetWidth;
        const x = room > 0 ? Math.round((Math.min(Math.max(page.scrollTop / room, 0), 1) * way) / 2) * 2 : 0;
        if (x !== at) hauler.classList.toggle('back', x < at);
        at = x;
        trail.style.setProperty('--x', `${x}px`);
        trail.style.setProperty('--frame', (x / 2) % FRAMES);
    }
    addEventListener('scroll', walk, { passive: true });
    new ResizeObserver(walk).observe(document.body);
    walk();
})();
