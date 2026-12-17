const search = document.querySelector('#search');
const catButtons = [...document.querySelectorAll('.cat-btn')];
const cards = [...document.querySelectorAll('#catalog .card')];
const count = document.querySelector('#result-count');
const nothing = document.querySelector('#nothing');

if (search && catButtons.length && count && nothing) {
  let selected = '';

  function filterCards() {
    const term = search.value.trim().toLowerCase();
    let visible = 0;

    cards.forEach(card => {
      const matchesText = !term || card.textContent.toLowerCase().includes(term);
      const matchesCat = !selected || card.dataset.category === selected;
      const show = matchesText && matchesCat;
      card.hidden = !show;
      if (show) visible += 1;
    });

    count.textContent = visible === 1 ? '1 app shown' : `${visible} apps shown`;
    nothing.hidden = visible !== 0;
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
