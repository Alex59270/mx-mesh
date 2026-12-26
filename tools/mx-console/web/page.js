'use strict';
// Affichage seulement : tout calcul sur la trace est dans `logique.js`. Aucune donnée n'est
// interprétée comme du HTML : elle passe par `textContent`.
const $ = id => document.getElementById(id);
const adresse = new URLSearchParams(location.search);
const GAUCHE = 48;
const DROITE = 72;
// Sous le titre d'un graphique, la rangée des étiquettes de coupure commence ici.
const TITRE = 16;

// La trace entière, et ce qui en est affiché sur la période choisie.
let complete = null;
let trace = null;
let periode = adresse.get('periode');
let t = 0;
let graphes = [];
let carte = null;
let lecture = null;
let cellules = null;

const couleur = n => (n < 8 ? `var(--c${n})` : 'var(--texte2)');
const compte = (signe, n, mot) => (n ? `${signe}${n} ${mot}${n > 1 ? 's' : ''}` : '');

const el = (parent, nom, attributs = {}, texte) => {
  const svg = nom === 'svg' || parent instanceof SVGElement;
  const e = svg ? document.createElementNS('http://www.w3.org/2000/svg', nom)
    : document.createElement(nom);
  for (const [cle, valeur] of Object.entries(attributs)) e.setAttribute(cle, valeur);
  if (texte !== undefined) e.textContent = texte;
  parent.appendChild(e);
  return e;
};

const message = texte => { $('message').textContent = texte; };

async function demander(url) {
  const reponse = await fetch(url);
  const corps = await reponse.text();
  if (!reponse.ok) throw new Error(corps || `réponse ${reponse.status}`);
  return corps;
}

// ---- graphiques temporels

const abscisse = (g, instant) => GAUCHE + (g.largeur - GAUCHE - DROITE) * instant / trace.duree;

function duree(ms) {
  if (ms >= 3600000) return `${ms / 3600000} h`;
  if (ms >= 60000) return `${ms / 60000} min`;
  return `${ms / 1000} s`;
}

// Fond commun : bandes de coupure étiquetées, grille, axe du temps, curseurs. `sens` = [lien, sens]
// limite les bandes à ce lien ; `null` les montre toutes.
function graphe(parent, id, hauteur, haut, max, intervalles, titre, avecAxe, sens) {
  const svg = el($(parent), 'svg', { id, height: hauteur });
  const g = { svg, hauteur, sens, largeur: svg.clientWidth };
  const bas = hauteur - (avecAxe ? 16 : 4);
  const graduations = MX.graduations(max, intervalles);
  g.ordonnee = v => bas - (bas - haut) * v / graduations[graduations.length - 1];
  for (const bande of MX.bandes(sens ? [trace.liens[sens[0]]] : trace.liens, trace.duree)) {
    const x = abscisse(g, bande.debut);
    const w = abscisse(g, bande.fin) - x;
    el(svg, 'rect', { class: 'bande', x, y: TITRE, width: w, height: bas - TITRE });
    const etiquette = MX.etiquette(bande.noms, w, sens !== null);
    el(svg, 'text', { class: 'secondaire', x: x + 3, y: TITRE + 10 }, etiquette);
  }
  if (titre) el(svg, 'text', { x: GAUCHE, y: 12 }, titre);
  for (const v of graduations) {
    const y = g.ordonnee(v);
    el(svg, 'line', { class: v ? 'grille' : 'axe', x1: GAUCHE, x2: g.largeur - DROITE, y1: y, y2: y });
    el(svg, 'text', { class: 'secondaire', x: GAUCHE - 4, y: y + 4, 'text-anchor': 'end' }, v);
  }
  if (avecAxe) {
    const pas = MX.pas(trace.duree, 10);
    for (let v = 0; v <= trace.duree; v += pas) {
      el(svg, 'text', { class: 'secondaire', x: abscisse(g, v), y: hauteur - 3,
        'text-anchor': 'middle' }, v === 0 ? '0' : duree(v));
    }
  }
  return g;
}

function curseurs(g) {
  g.survol = el(g.svg, 'line', { class: 'survol', y1: TITRE, y2: g.hauteur, visibility: 'hidden' });
  g.curseur = el(g.svg, 'line', { class: 'curseur', y1: TITRE, y2: g.hauteur });
  g.svg.addEventListener('pointermove', e => survoler(g, e));
  g.svg.addEventListener('pointerleave', () => {
    $('bulle').hidden = true;
    graphes.forEach(x => x.survol.setAttribute('visibility', 'hidden'));
  });
  g.svg.addEventListener('click', e => { aller(instantSous(g, e)); partager(); });
  graphes.push(g);
}

function instantSous(g, e) {
  const x = e.clientX - g.svg.getBoundingClientRect().left;
  const part = (x - GAUCHE) / (g.largeur - GAUCHE - DROITE);
  return Math.round(Math.min(1, Math.max(0, part)) * trace.duree);
}

function survoler(g, e) {
  const instant = instantSous(g, e);
  for (const x of graphes) {
    x.survol.setAttribute('x1', abscisse(x, instant));
    x.survol.setAttribute('x2', abscisse(x, instant));
    x.survol.setAttribute('visibility', 'visible');
  }
  const bulle = $('bulle');
  bulle.textContent = MX.bulle(trace, instant, g.sens).join('\n');
  bulle.hidden = false;
  const droite = e.clientX + 14 + bulle.offsetWidth < innerWidth;
  bulle.style.left = `${droite ? e.clientX + 14 : e.clientX - 14 - bulle.offsetWidth}px`;
  bulle.style.top = `${Math.min(e.clientY + 14, innerHeight - bulle.offsetHeight - 4)}px`;
}

function courbes() {
  // Sans `...` : une longue trace dépasserait le nombre d'arguments permis.
  const max = trace.manquantes.reduce((m, s) =>
    s.v.reduce((x, v, i) => (s.t[i] <= trace.duree ? Math.max(x, v) : x), m), 1);
  const g = graphe('retard', 'graphe-retard', 236, 34, max, 4, null, true, null);
  const colonnes = Math.max(1, Math.floor(g.largeur - GAUCHE - DROITE));
  const fins = trace.manquantes.map((serie, n) => {
    const maxima = MX.regrouper(serie, 0, trace.duree, colonnes);
    let d = `M${GAUCHE} ${g.ordonnee(maxima[0])}`;
    for (let c = 1; c < colonnes; c++) {
      if (maxima[c] !== maxima[c - 1]) d += `H${GAUCHE + c}V${g.ordonnee(maxima[c])}`;
    }
    const chemin = el(g.svg, 'path', { class: 'courbe', d: `${d}H${GAUCHE + colonnes}` });
    chemin.style.stroke = couleur(n);
    return { n, y: g.ordonnee(maxima[colonnes - 1]) };
  });
  if (trace.noms.length <= 4) {
    // Noms au bout des courbes, écartés quand elles finissent à la même valeur.
    let libre = g.hauteur - 16;
    for (const fin of fins.sort((a, b) => b.y - a.y)) {
      const y = Math.min(fin.y, libre);
      libre = y - 13;
      const x = g.largeur - DROITE + 4;
      el(g.svg, 'rect', { x, y: y - 4, width: 8, height: 8 }).style.fill = couleur(fin.n);
      el(g.svg, 'text', { x: x + 11, y: y + 4 }, trace.noms[fin.n]);
    }
  }
  curseurs(g);
}

function barres() {
  const max = Math.max(1, ...trace.liens.flatMap(l => l.sens.flatMap(s => s.octets)));
  trace.liens.forEach((lien, l) => lien.sens.forEach((sens, s) => {
    const [de, vers] = s === 0 ? [lien.a, lien.b] : [lien.b, lien.a];
    const dernier = l === trace.liens.length - 1 && s === 1;
    const titre = `${lien.nom} : ${trace.noms[de]} → ${trace.noms[vers]} (octets)`;
    // De haut en bas : titre, coupures, trames perdues, trames refusées, octets.
    const g = graphe('trafic', `trafic-l${l}-s${s}`, dernier ? 112 : 100, 52, max, 2, titre,
      dernier, [l, s]);
    let d = '';
    for (let i = 0; i < trace.nombre; i++) {
      const x = abscisse(g, i * trace.pas);
      const w = Math.max(1, abscisse(g, Math.min(trace.duree, (i + 1) * trace.pas)) - x - 1);
      if (sens.octets[i]) {
        d += `M${x} ${g.ordonnee(0)}V${g.ordonnee(sens.octets[i])}h${w}V${g.ordonnee(0)}z`;
      }
    }
    el(g.svg, 'path', { d }).style.fill = couleur(de);
    for (const [classe, signe, valeurs, y] of [
      ['perdu', '✕', sens.perdues, TITRE + 17], ['refuse', '▲', sens.refusees, TITRE + 28]]) {
      valeurs.forEach((v, i) => {
        if (v) {
          el(g.svg, 'text', { class: classe, x: abscisse(g, (i + 0.5) * trace.pas), y: y + 5,
            'text-anchor': 'middle' }, signe);
        }
      });
    }
    curseurs(g);
  }));
}

// ---- carte

function dessinerCarte(positions) {
  const svg = $('carte');
  svg.replaceChildren();
  const hauteur = trace.noms.length > 3 ? 420 : 200;
  svg.setAttribute('height', hauteur);
  const largeur = svg.clientWidth;
  const points = positions.map(p => ({
    x: 90 + p.x * (largeur - 180), y: 40 + p.y * (hauteur - 90),
  }));
  const paires = {};
  const liens = trace.liens.map(lien => {
    const a = points[lien.a];
    const b = points[lien.b];
    // Deux liens entre les mêmes nœuds sont écartés l'un de l'autre.
    const paire = [lien.a, lien.b].sort().join('-');
    const rang = paires[paire] = (paires[paire] ?? -1) + 1;
    const n = Math.hypot(b.x - a.x, b.y - a.y) || 1;
    const dx = -(b.y - a.y) / n * 30 * rang;
    const dy = (b.x - a.x) / n * 30 * rang;
    const trait = el(svg, 'line', { x1: a.x + dx, y1: a.y + dy, x2: b.x + dx, y2: b.y + dy });
    const milieu = { x: (a.x + b.x) / 2 + dx, y: (a.y + b.y) / 2 + dy };
    const nom = el(svg, 'text', { class: 'halo nom', x: milieu.x, y: milieu.y - 8,
      'text-anchor': 'middle' });
    const sens = [[lien.a, a, b], [lien.b, b, a]].map(([de, depuis, vers], s) => {
      // Au quart du lien, et plus loin sur un lien court pour ne pas couvrir le nom du nœud.
      const part = Math.min(0.42, Math.max(0.25, 56 / n));
      const angle = Math.atan2(vers.y - depuis.y, vers.x - depuis.x) * 180 / Math.PI;
      const fleche = el(svg, 'path', { d: 'M-7 -6L7 0L-7 6z', transform:
        `translate(${depuis.x + (vers.x - depuis.x) * part + dx} ` +
        `${depuis.y + (vers.y - depuis.y) * part + dy}) rotate(${angle})` });
      fleche.style.fill = couleur(de);
      const texte = el(svg, 'text', { class: 'halo', x: milieu.x, y: milieu.y + 16 + 13 * s,
        'text-anchor': 'middle' });
      return { de, vers: s === 0 ? lien.b : lien.a, fleche, texte };
    });
    return { trait, nom, sens };
  });
  const noeuds = trace.noms.map((nom, n) => {
    const { x, y } = points[n];
    el(svg, 'circle', { cx: x, cy: y, r: 13 }).style.fill = couleur(n);
    el(svg, 'text', { class: 'halo nom', x, y: y + 27, 'text-anchor': 'middle' }, nom);
    return el(svg, 'text', { class: 'halo nom secondaire', x, y: y + 40, 'text-anchor': 'middle' });
  });
  // Les textes des liens passent au-dessus de tous les traits et flèches.
  liens.forEach(l => svg.append(l.nom, ...l.sens.map(s => s.texte)));
  carte = { positions, liens, noeuds };
}

// ---- instant courant

function tables() {
  $('table-noeuds').replaceChildren();
  $('table-liens').replaceChildren();
  const rangee = (corps, fixes, ids) => {
    const tr = el($(corps), 'tr');
    fixes.forEach(texte => el(tr, 'td', {}, texte));
    return ids.map(id => el(tr, 'td', { id }));
  };
  cellules = {
    noeuds: trace.noms.map((nom, n) =>
      rangee('table-noeuds', [nom], [`n${n}-manquantes`, `n${n}-detenues`])),
    liens: trace.liens.map((lien, l) => [0, 1].map(s => {
      const [de, vers] = s === 0 ? [lien.a, lien.b] : [lien.b, lien.a];
      return rangee('table-liens', [lien.nom, `${trace.noms[de]} → ${trace.noms[vers]}`],
        ['etat', 'octets', 'perdues', 'refusees'].map(c => `l${l}-s${s}-${c}`));
    })),
  };
}

const ecrire = (e, texte) => { if (e.textContent !== String(texte)) e.textContent = texte; };

function aller(instant) {
  t = Math.min(trace.duree, Math.max(0, instant));
  $('curseur').value = t;
  ecrire($('instant'), `${MX.instant(t)} / ${MX.instant(trace.duree)}`);
  for (const g of graphes) {
    g.curseur.setAttribute('x1', abscisse(g, t));
    g.curseur.setAttribute('x2', abscisse(g, t));
  }
  const etat = MX.etatA(trace, t);
  const intervalle = `Trafic de ${MX.instant(etat.debut)} à ${MX.instant(etat.fin)}`;
  ecrire($('intervalle-carte'), intervalle);
  ecrire($('intervalle'), intervalle);
  etat.noeuds.forEach((n, i) => {
    ecrire(cellules.noeuds[i][0], n.manquantes);
    ecrire(cellules.noeuds[i][1], n.detenues);
    ecrire(carte.noeuds[i], `manquantes : ${n.manquantes}`);
  });
  etat.liens.forEach((lien, l) => {
    const { trait, nom, sens } = carte.liens[l];
    trait.setAttribute('class', lien.coupe ? 'lien coupe' : 'lien');
    ecrire(nom, trace.liens[l].nom + (lien.coupe ? ' · coupé' : ''));
    lien.sens.forEach((v, s) => {
      const cases = cellules.liens[l][s];
      [lien.coupe ? 'coupé' : 'actif', v.octets, v.perdues, v.refusees]
        .forEach((valeur, i) => ecrire(cases[i], valeur));
      const actif = v.octets || v.perdues || v.refusees;
      sens[s].fleche.setAttribute('visibility', v.octets && !lien.coupe ? 'visible' : 'hidden');
      ecrire(sens[s].texte, actif ? `${trace.noms[sens[s].de]} → ${trace.noms[sens[s].vers]} : ` +
        `${v.octets} o` + compte(' ✕', v.perdues, 'perdue') + compte(' ▲', v.refusees, 'refusée') : '');
    });
  });
}

function partager() {
  adresse.set('t', t / 1000);
  if ($('periode').value === 'accord') adresse.set('periode', 'accord');
  else adresse.delete('periode');
  history.replaceState(null, '', `?${adresse}`);
}

function pause() {
  if (lecture !== null) cancelAnimationFrame(lecture);
  lecture = null;
  $('jouer').textContent = 'Lecture';
}

function jouer() {
  if (lecture !== null) { pause(); partager(); return; }
  if (t >= trace.duree) aller(0);
  let avant = null;
  const image = maintenant => {
    if (avant !== null) aller(t + (maintenant - avant) * Number($('vitesse').value));
    avant = maintenant;
    if (t >= trace.duree) { pause(); partager(); return; }
    lecture = requestAnimationFrame(image);
  };
  $('jouer').textContent = 'Pause';
  lecture = requestAnimationFrame(image);
}

function dessiner() {
  graphes = [];
  $('retard').replaceChildren();
  $('trafic').replaceChildren();
  dessinerCarte(carte ? carte.positions : MX.disposer(trace.noms.length, trace.liens));
  courbes();
  barres();
  aller(t);
}

// Découpe la trace sur la période choisie et redessine : rien n'est redemandé au serveur.
function appliquer() {
  const fin = MX.finAccord(complete);
  const accord = periode === 'accord' && fin !== null;
  $('periode').disabled = fin === null;
  $('periode').value = accord ? 'accord' : 'tout';
  $('periode-note').textContent = fin === null ? 'pas d\'accord entre les nœuds : durée entière' : '';
  trace = accord ? MX.vue(complete, fin) : complete;
  $('curseur').max = trace.duree;
  // Un dixième d'intervalle par flèche du clavier.
  $('curseur').step = Math.max(100, trace.pas / 10);
  $('note-trafic').textContent = `Octets acceptés par la liaison par intervalle de ` +
    `${duree(trace.pas)} (les trames perdues et refusées n'y sont pas). ` +
    `Même échelle pour tous les liens.`;
  dessiner();
}

function afficher(entete) {
  $('contenu').hidden = false;
  $('lecture').hidden = false;
  const r = trace.resultat;
  const oui = v => (v ? 'oui' : 'non');
  $('resume').textContent = `${entete.scenario}, graine ${entete.graine} — dernière réunion à ` +
    `${MX.instant(r.reunion_ms)} ; ` +
    (r.t_converge_ms === null ? 'aucun accord' : `accord ${r.t_converge_ms / 1000} s après`) +
    ` ; journaux identiques : ${oui(r.identical_journals)} ; ` +
    `états identiques : ${oui(r.identical_states)}`;
  const legende = $('legende');
  legende.replaceChildren();
  if (trace.noms.length > 1) {
    trace.noms.forEach((nom, n) => {
      el(legende, 'span', { class: 'pastille' }).style.background = couleur(n);
      legende.append(nom);
    });
  }
  tables();
  carte = null;
  appliquer();
}

async function lancer() {
  pause();
  const entete = { scenario: $('scenario').value, graine: $('graine').value.trim() };
  $('lancer').disabled = true;
  document.body.dataset.etat = 'calcul';
  message('Calcul en cours…');
  try {
    const texte = await demander(
      `/trace?scenario=${encodeURIComponent(entete.scenario)}` +
      `&graine=${encodeURIComponent(entete.graine)}`);
    complete = MX.lireTrace(texte);
    trace = complete;
    afficher(entete);
    message('');
    document.body.dataset.etat = 'pret';
    adresse.set('scenario', entete.scenario);
    adresse.set('graine', entete.graine);
    partager();
  } catch (erreur) {
    message(`Échec : ${erreur.message}`);
    document.body.dataset.etat = 'echec';
  }
  $('lancer').disabled = false;
}

async function demarrer() {
  if (adresse.get('theme') === 'sombre' ||
      (adresse.get('theme') !== 'clair' && matchMedia('(prefers-color-scheme: dark)').matches)) {
    document.documentElement.dataset.theme = 'sombre';
  }
  for (const v of [1, 10, 60, 300, 1000]) el($('vitesse'), 'option', { value: v }, `× ${v}`);
  $('vitesse').value = '60';
  $('commandes').addEventListener('submit', e => { e.preventDefault(); t = 0; lancer(); });
  $('jouer').addEventListener('click', jouer);
  $('curseur').addEventListener('input', () => { pause(); aller(Number($('curseur').value)); });
  $('curseur').addEventListener('change', partager);
  $('periode').addEventListener('change', () => {
    periode = $('periode').value;
    pause();
    appliquer();
    partager();
  });
  addEventListener('resize', () => { if (trace) dessiner(); });
  try {
    for (const nom of JSON.parse(await demander('/scenarios'))) {
      el($('scenario'), 'option', { value: nom }, nom);
    }
  } catch (erreur) {
    message(`Échec : ${erreur.message}`);
    return;
  }
  const nom = adresse.get('scenario');
  if (nom === null) return;
  // Un nom hors liste est envoyé tel quel : le refus du serveur est alors affiché.
  if (![...$('scenario').options].some(o => o.value === nom)) {
    el($('scenario'), 'option', { value: nom }, nom);
  }
  $('scenario').value = nom;
  $('graine').value = adresse.get('graine') ?? '1';
  t = Math.round(Number(adresse.get('t') ?? 0) * 1000) || 0;
  lancer();
}

demarrer();
