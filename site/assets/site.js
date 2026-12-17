const search = document.querySelector('#search');
const catButtons = [...document.querySelectorAll('.cat-btn')];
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
  }));
  let selected = '';

  function filterCards() {
    const term = search.value.trim().toLowerCase();
    const filtering = Boolean(term || selected);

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
      .filter(({ card }) => {
        const hay = (card.dataset.search || card.textContent || '').toLowerCase();
        const matchesText = !term || hay.includes(term);
        const matchesCat = !selected || card.dataset.category === selected;
        return matchesText && matchesCat;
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

  search.addEventListener('input', filterCards);

  catButtons.forEach(btn => {
    btn.addEventListener('click', () => {
      selected = btn.dataset.category || '';
      catButtons.forEach(other => {
        other.setAttribute('aria-pressed', other === btn ? 'true' : 'false');
      });
      filterCards();
    });
  });

  filterCards();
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
