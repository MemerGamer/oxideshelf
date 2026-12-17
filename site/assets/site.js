const search = document.querySelector('#search');
const category = document.querySelector('#category');
const count = document.querySelector('#result-count');
const nothing = document.querySelector('#nothing');
function filterCards() {
  const term = search.value.trim().toLowerCase();
  const selected = category.value;
  const foundApps = new Set();
  document.querySelectorAll('.product').forEach(group => {
    let groupCount = 0;
    group.querySelectorAll('.card').forEach(card => {
      const match = card.textContent.toLowerCase().includes(term) && (!selected || card.dataset.category.toLowerCase() === selected);
      card.hidden = !match;
      if (match) { foundApps.add(card.dataset.app); groupCount += 1; }
    });
    group.hidden = groupCount === 0;
  });
  const visible = foundApps.size;
  count.textContent = visible + (visible === 1 ? ' app shown' : ' apps shown');
  nothing.hidden = visible !== 0;
}
search.addEventListener('input', filterCards);
category.addEventListener('change', filterCards);
filterCards();
