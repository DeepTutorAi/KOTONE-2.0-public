// Page navigation. The entry module registers the refresh that runs when a page is shown,
// because that refresh reaches every page module and this module sits below them.

import { appSettings } from "./state.js";

let refreshShownPage;

export function setPageRefresh(refresh) {
  refreshShownPage = refresh;
}

// The icon rail shows sections; each page belongs to one, and that section's rail item is
// marked current while the page shows.
const RAIL_SECTION_BY_PAGE = {
  library: "library",
  game: "library",
  model: "ai",
  settings: "settings",
  developer: "developer",
};

export function railSectionForPage(pageName) {
  return Object.hasOwn(RAIL_SECTION_BY_PAGE, pageName) ? RAIL_SECTION_BY_PAGE[pageName] : null;
}

const PAGE_ID_PREFIX = "page-";

function activePage(pages) {
  return pages.find((page) => page.classList.contains("active")) || null;
}

// A newly shown page starts at its top. Keyboard focus left on the page that was just hidden
// moves to the new page's title, so keyboard and screen reader users continue from there.
function startShownPage(page, hiddenPage) {
  const main = document.querySelector(".cc-main");
  if (main) main.scrollTop = 0;
  if (!hiddenPage?.contains(document.activeElement)) return;
  [...page.querySelectorAll(".cc-page-title")].find((title) => title.checkVisibility())?.focus();
}

export function navigateTo(pageName) {
  // The Developer page exists only in developer mode, whatever asks for it.
  if (DEVELOPER_PAGES.includes(pageName) && !developerModeEnabled()) return;
  const section = railSectionForPage(pageName);
  // Rail items match by section; in-page tabs such as the developer pages match by page.
  document.querySelectorAll(".cc-nav-btn").forEach((btn) => {
    const current = btn.dataset.railSection
      ? btn.dataset.railSection === section
      : btn.dataset.page === pageName;
    btn.classList.toggle("active", current);
    btn.setAttribute("aria-current", current ? "page" : "false");
  });
  const pages = [...document.querySelectorAll(".cc-page")];
  const hiddenPage = activePage(pages);
  const shownPage = pages.find((page) => page.id === `${PAGE_ID_PREFIX}${pageName}`) || null;
  pages.forEach((page) => page.classList.toggle("active", page === shownPage));
  // Trigger page-specific refresh; it runs first so that the title it shows can take focus.
  refreshShownPage(pageName);
  if (shownPage && shownPage !== hiddenPage) startShownPage(shownPage, hiddenPage);
}

export const DEVELOPER_PAGES = ["developer"];

export function developerModeEnabled() {
  return Boolean(appSettings?.developer_mode);
}

/** Scrolls the section headed by `headingSelector` into view and gives the heading focus. */
export function showPageSection(headingSelector) {
  const heading = document.querySelector(headingSelector);
  if (!heading) return;
  heading.scrollIntoView({ block: "start" });
  heading.focus();
}
