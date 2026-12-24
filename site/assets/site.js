const search = document.querySelector('#search');
const catButtons = [...document.querySelectorAll('.cat-btn')];
const systemButtons = [...document.querySelectorAll('.filter-btn[data-system]')];
const packageButtons = [...document.querySelectorAll('.filter-btn[data-package]')];
const packageFilter = document.querySelector('#package-filter');
const catalog = document.querySelector('#catalog');
const flatResults = document.querySelector('#flat-results');
const count = document.querySelector('#result-count');
const nothing = document.querySelector('#nothing');

if (search && catButtons.length && catalog && flatResults && count && nothing) {
  const cards = [...catalog.querySelectorAll('.card')];
  const homes = cards.map(card => ({
    card,
    parent: card.parentElement,
    name: (card.querySelector('h3')?.textContent || '').trim().toLowerCase(),
    systems: (card.dataset.systems || '').split(/\s+/).filter(Boolean),
    packages: (card.dataset.linuxPackages || '').split(/\s+/).filter(Boolean),
  }));

  const validValues = (buttons, key) =>
    new Set(buttons.map(btn => btn.dataset[key] || ''));

  const validCategories = validValues(catButtons, 'category');
  const validSystems = validValues(systemButtons, 'system');
  const validPackages = validValues(packageButtons, 'package');

  let selectedCategory = '';
  let selectedSystem = '';
  let selectedPackage = '';

  function syncPressed(buttons, key, value) {
    buttons.forEach(btn => {
      btn.setAttribute('aria-pressed', (btn.dataset[key] || '') === value ? 'true' : 'false');
    });
  }

  function readQueryParams() {
    const params = new URLSearchParams(window.location.search);
    const q = params.get('q') || '';
    const cat = params.get('category') || '';
    const sys = params.get('system') || '';
    const pkg = params.get('package') || '';

    search.value = q;
    selectedCategory = validCategories.has(cat) ? cat : '';
    selectedSystem = validSystems.has(sys) ? sys : '';
    selectedPackage = validPackages.has(pkg) ? pkg : '';

    // A link with only a package is a link for Linux.
    if (selectedPackage && !selectedSystem) selectedSystem = 'linux';

    syncPressed(catButtons, 'category', selectedCategory);
    syncSystem();
  }

  // The package types exist only on Linux, so the choice is shown only there.
  function syncSystem() {
    const linux = selectedSystem === 'linux';
    if (!linux) selectedPackage = '';
    if (packageFilter) packageFilter.hidden = !linux;
    syncPressed(systemButtons, 'system', selectedSystem);
    syncPressed(packageButtons, 'package', selectedPackage);
  }

  function writeQueryParams() {
    const params = new URLSearchParams();
    const q = search.value.trim();
    if (q) params.set('q', q);
    if (selectedCategory) params.set('category', selectedCategory);
    if (selectedSystem) params.set('system', selectedSystem);
    if (selectedPackage) params.set('package', selectedPackage);
    const qs = params.toString();
    const nextUrl = qs
      ? `${window.location.pathname}?${qs}${window.location.hash}`
      : `${window.location.pathname}${window.location.hash}`;
    window.history.replaceState(null, '', nextUrl);
  }

  function filterCards(syncUrl = true) {
    const terms = search.value.toLowerCase().split(/\s+/).filter(Boolean);
    const filtering = Boolean(terms.length || selectedCategory || selectedSystem || selectedPackage);

    if (syncUrl) {
      writeQueryParams();
    }

    if (!filtering) {
      flatResults.hidden = true;
      catalog.hidden = false;
      homes.forEach(({ card, parent }) => {
        card.hidden = false;
        if (card.parentElement !== parent) {
          parent.appendChild(card);
        }
      });
      count.textContent = cards.length === 1 ? '1 app shown' : `${cards.length} apps shown`;
      nothing.hidden = true;
      return;
    }

    const matched = homes
      .filter(({ card, systems, packages }) => {
        const hay = (card.dataset.search || card.textContent || '').toLowerCase();
        // Every word has to be there, in any order, as in the launcher.
        const matchesText = terms.every(term => hay.includes(term));
        const matchesCat = !selectedCategory || card.dataset.category === selectedCategory;
        const matchesSys = !selectedSystem || systems.includes(selectedSystem);
        const matchesPkg = !selectedPackage || packages.includes(selectedPackage);
        return matchesText && matchesCat && matchesSys && matchesPkg;
      })
      .sort((a, b) => a.name.localeCompare(b.name));

    catalog.hidden = true;
    flatResults.replaceChildren(
      ...matched.map(({ card }) => {
        card.hidden = false;
        return card;
      })
    );
    flatResults.hidden = matched.length === 0;
    count.textContent = matched.length === 1 ? '1 app shown' : `${matched.length} apps shown`;
    nothing.hidden = matched.length !== 0;
  }

  search.addEventListener('input', () => filterCards(true));

  catButtons.forEach(btn => {
    btn.addEventListener('click', () => {
      selectedCategory = btn.dataset.category || '';
      syncPressed(catButtons, 'category', selectedCategory);
      filterCards(true);
    });
  });

  systemButtons.forEach(btn => {
    btn.addEventListener('click', () => {
      selectedSystem = btn.dataset.system || '';
      syncSystem();
      filterCards(true);
    });
  });

  packageButtons.forEach(btn => {
    btn.addEventListener('click', () => {
      selectedPackage = btn.dataset.package || '';
      syncPressed(packageButtons, 'package', selectedPackage);
      filterCards(true);
    });
  });

  window.addEventListener('popstate', () => {
    readQueryParams();
    filterCards(false);
  });

  readQueryParams();
  filterCards(false);
}

const shotDialog = document.querySelector('#shot-dialog');
if (shotDialog && typeof shotDialog.showModal === 'function') {
  const dialogImg = shotDialog.querySelector('#shot-dialog-img');
  const dialogCap = shotDialog.querySelector('#shot-dialog-cap');
  const dialogSource = shotDialog.querySelector('#shot-dialog-source');
  const dialogClose = shotDialog.querySelector('.shot-dialog-close');
  let lastTrigger = null;

  document.querySelectorAll('.shot-open').forEach(link => {
    link.addEventListener('click', event => {
      event.preventDefault();
      lastTrigger = link;
      if (dialogImg) {
        dialogImg.src = link.dataset.shotSrc || link.getAttribute('href') || '';
        dialogImg.alt = link.dataset.shotAlt || '';
      }
      if (dialogCap) {
        dialogCap.textContent = link.dataset.shotAlt || '';
      }
      if (dialogSource) {
        dialogSource.href = link.dataset.shotSource || '#';
        dialogSource.textContent = link.dataset.shotRepo
          ? `Picture from ${link.dataset.shotRepo}`
          : 'View source picture';
      }
      shotDialog.showModal();
    });
  });

  if (dialogClose) {
    dialogClose.addEventListener('click', () => shotDialog.close());
  }

  shotDialog.addEventListener('click', event => {
    if (event.target === shotDialog) {
      shotDialog.close();
    }
  });

  shotDialog.addEventListener('close', () => {
    if (dialogImg) {
      dialogImg.removeAttribute('src');
    }
    if (lastTrigger && typeof lastTrigger.focus === 'function') {
      lastTrigger.focus();
      lastTrigger = null;
    }
  });
}
