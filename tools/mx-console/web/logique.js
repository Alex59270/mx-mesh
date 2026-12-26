'use strict';
// Lecture de la trace, état à un instant et regroupement des points : aucun accès au document.
const MX = {};

// Durée d'intervalle du trafic, en ms : la plus petite de cette suite qui en donne `max` au plus.
MX.PAS = [100, 200, 500, 1000, 2000, 5000, 10000, 15000, 30000, 60000, 120000, 300000, 600000,
  1800000, 3600000];

MX.pas = (duree, max) =>
  MX.PAS.find(p => Math.ceil(duree / p) <= max) || Math.ceil(duree / max);

MX.lireTrace = (texte, maxIntervalles = 240) => {
  const lignes = texte.split('\n').filter(l => l !== '');
  if (lignes.length === 0) throw new Error('trace vide');
  const entete = JSON.parse(lignes[0]);
  if (entete.type !== 'header' || entete.format_version !== 1) {
    throw new Error(`format de trace ${entete.format_version} : seule la version 1 est lue`);
  }
  const serie = () => ({ t: [], v: [] });
  const trace = {
    noms: entete.nodes,
    duree: entete.duration_ms,
    manquantes: entete.nodes.map(serie),
    detenues: entete.nodes.map(serie),
    // Une coupure jamais rétablie n'a pas de fin.
    liens: entete.links.map(l => ({ nom: l.name, a: l.a, b: l.b, coupures: [] })),
    trames: [],
    resultat: null,
  };
  const poser = (s, t, v) => { s.t.push(t); s.v.push(v); };
  for (let i = 1; i < lignes.length; i++) {
    const e = JSON.parse(lignes[i]);
    const lien = trace.liens[e.link];
    switch (e.type) {
      case 'journal':
        poser(trace.manquantes[e.node], e.t_ms, e.missing);
        poser(trace.detenues[e.node], e.t_ms, e.held);
        break;
      case 'sent': case 'lost': case 'lost_asleep': case 'dropped': trace.trames.push(e); break;
      case 'cut': lien.coupures.push([e.t_ms, Infinity]); break;
      case 'restore': lien.coupures[lien.coupures.length - 1][1] = e.t_ms; break;
      case 'result': trace.resultat = e; break;
    }
  }
  if (trace.resultat === null) throw new Error('trace tronquée : pas de ligne « result »');
  return MX.vue(trace, trace.duree, maxIntervalles);
};

// La trace de 0 à `fin` compris : trafic regroupé en intervalles à la mesure de cette période, sans
// les trames postérieures. Les séries et les coupures restent entières, les lecteurs s'arrêtent à
// `duree`.
MX.vue = (trace, fin, maxIntervalles = 240) => {
  const pas = MX.pas(fin, maxIntervalles);
  const nombre = Math.max(1, Math.ceil(fin / pas));
  const sens = () => ({
    octets: new Array(nombre).fill(0),
    perdues: new Array(nombre).fill(0),
    refusees: new Array(nombre).fill(0),
  });
  const liens = trace.liens.map(l => ({ ...l, sens: [sens(), sens()] }));
  for (const e of trace.trames) {
    if (e.t_ms > fin) continue;
    const s = liens[e.link].sens[e.dir === 'forward' ? 0 : 1];
    const rang = Math.min(nombre - 1, Math.floor(e.t_ms / pas));
    if (e.type === 'sent') s.octets[rang] += e.len;
    else if (e.type === 'dropped') s.refusees[rang] += 1;
    else s.perdues[rang] += 1;
  }
  return { ...trace, duree: fin, pas, nombre, liens };
};

// Fin de la période « jusqu'à l'accord » : un vingtième après l'accord, arrondi au pas rond
// supérieur, sans dépasser la durée. `null` si les nœuds ne se sont pas accordés.
MX.finAccord = trace => {
  const { reunion_ms: reunion, t_converge_ms: accord } = trace.resultat;
  if (accord === null) return null;
  const vise = (reunion + accord) * 1.05;
  const pas = MX.pas(vise, 20);
  return Math.min(trace.duree, Math.max(1, Math.ceil(vise / pas)) * pas);
};

// Valeur en cours à `t` d'une série en escalier : celle du dernier point à `t` ou avant, sinon 0.
MX.valeurA = (serie, t) => {
  let bas = 0;
  let haut = serie.t.length;
  while (bas < haut) {
    const milieu = (bas + haut) >> 1;
    if (serie.t[milieu] <= t) bas = milieu + 1; else haut = milieu;
  }
  return bas === 0 ? 0 : serie.v[bas - 1];
};

// Maximum de la série dans chacune des `colonnes` entre `debut` et `fin`, valeur entrante comprise.
MX.regrouper = (serie, debut, fin, colonnes) => {
  const largeur = (fin - debut) / colonnes;
  const maxima = new Array(colonnes);
  let i = 0;
  let courante = 0;
  for (let c = 0; c < colonnes; c++) {
    while (i < serie.t.length && serie.t[i] <= debut + c * largeur) courante = serie.v[i++];
    let max = courante;
    const derniere = c === colonnes - 1;
    while (i < serie.t.length &&
        (derniere ? serie.t[i] <= fin : serie.t[i] < debut + (c + 1) * largeur)) {
      courante = serie.v[i++];
      max = Math.max(max, courante);
    }
    maxima[c] = max;
  }
  return maxima;
};

MX.etatA = (trace, t) => {
  const rang = Math.min(trace.nombre - 1, Math.floor(t / trace.pas));
  return {
    debut: rang * trace.pas,
    fin: Math.min(trace.duree, (rang + 1) * trace.pas),
    noeuds: trace.noms.map((_, n) => ({
      manquantes: MX.valeurA(trace.manquantes[n], t),
      detenues: MX.valeurA(trace.detenues[n], t),
    })),
    liens: trace.liens.map(l => ({
      coupe: l.coupures.some(([de, a]) => de <= t && t < a),
      sens: l.sens.map(s => ({
        octets: s.octets[rang], perdues: s.perdues[rang], refusees: s.refusees[rang],
      })),
    })),
  };
};

// Bandes de coupure, sans recouvrement : chacune nomme les liens coupés pendant toute sa durée.
MX.bandes = (liens, fin = Infinity) => {
  const bornes = [...new Set(liens.flatMap(l => l.coupures.flat()).map(t => Math.min(t, fin)))]
    .sort((x, y) => x - y);
  return bornes.slice(1).map((fin, i) => ({
    debut: bornes[i],
    fin,
    noms: liens.filter(l => l.coupures.some(([de, a]) => de <= bornes[i] && fin <= a))
      .map(l => l.nom),
  })).filter(b => b.noms.length > 0);
};

// Étiquette d'une bande large de `largeur` pixels : elle ne dit jamais « coupé » sans le lien, sauf
// si le graphique est celui d'un seul lien, que son titre nomme. Vide quand rien ne tient.
MX.etiquette = (noms, largeur, seul) => {
  const long = `coupé : ${noms.join(', ')}`;
  if (largeur > 6.5 * long.length) return long;
  return seul && largeur > 40 ? 'coupé' : '';
};

// Graduations rondes à partir de 0, à `intervalles` intervalles au plus ; la dernière vaut au moins
// `max` et sert de haut d'échelle.
MX.graduations = (max, intervalles) => {
  const brut = Math.max(1, max / intervalles);
  const base = 10 ** Math.floor(Math.log10(brut));
  const pas = base * [1, 2, 5, 10].find(m => m * base >= brut);
  const nombre = Math.max(1, Math.ceil(max / pas));
  return Array.from({ length: nombre + 1 }, (_, i) => i * pas);
};

// Lignes de la bulle de survol : pour le graphique d'un sens d'un lien (`sens` = [lien, sens]), ses
// seules valeurs et coupures ; sinon (`null`) le retard de chaque nœud et toutes les coupures.
MX.bulle = (trace, instant, sens) => {
  const etat = MX.etatA(trace, instant);
  const lignes = [MX.instant(instant)];
  if (sens) {
    const v = etat.liens[sens[0]].sens[sens[1]];
    lignes.push(`de ${MX.instant(etat.debut)} à ${MX.instant(etat.fin)}`,
      `${v.octets} o envoyés`, `${v.perdues} perdues`, `${v.refusees} refusées`);
  } else {
    etat.noeuds.forEach((n, i) => lignes.push(`${trace.noms[i]} : ${n.manquantes} manquantes`));
  }
  const coupes = trace.liens
    .filter((_, i) => etat.liens[i].coupe && (!sens || i === sens[0]))
    .map(l => l.nom);
  if (coupes.length) lignes.push(`coupé : ${coupes.join(', ')}`);
  return lignes;
};

// Place les `n` nœuds dans le carré unité : ressorts le long des liens, répulsion entre nœuds.
MX.disposer = (n, liens) => {
  const p = Array.from({ length: n }, (_, i) => ({
    x: Math.cos(2 * Math.PI * i / n), y: Math.sin(2 * Math.PI * i / n) * 0.6,
  }));
  for (let tour = 0; tour < 300; tour++) {
    const force = p.map(() => ({ x: 0, y: 0 }));
    const pousser = (i, j, intensite) => {
      const dx = p[j].x - p[i].x;
      const dy = p[j].y - p[i].y;
      force[i].x -= dx * intensite; force[i].y -= dy * intensite;
      force[j].x += dx * intensite; force[j].y += dy * intensite;
    };
    for (let i = 0; i < n; i++) {
      for (let j = i + 1; j < n; j++) {
        const d2 = (p[j].x - p[i].x) ** 2 + (p[j].y - p[i].y) ** 2 || 1e-6;
        pousser(i, j, 0.3 / d2);
      }
    }
    for (const l of liens) {
      const d = Math.hypot(p[l.b].x - p[l.a].x, p[l.b].y - p[l.a].y) || 1e-3;
      pousser(l.a, l.b, -(d - 1) / d);
    }
    const chaleur = 0.1 * (1 - tour / 300);
    p.forEach((point, i) => {
      const norme = Math.hypot(force[i].x, force[i].y) || 1;
      const pas = Math.min(norme, chaleur) / norme;
      point.x += force[i].x * pas;
      point.y += force[i].y * pas;
    });
  }
  // Le plus grand écart est mis à l'horizontale : la carte est plus large que haute.
  let angle = 0;
  let large = -1;
  p.forEach(a => p.forEach(b => {
    const d = Math.hypot(b.x - a.x, b.y - a.y);
    if (d > large) { large = d; angle = Math.atan2(b.y - a.y, b.x - a.x); }
  }));
  const tournes = p.map(a => ({
    x: a.x * Math.cos(angle) + a.y * Math.sin(angle),
    y: a.y * Math.cos(angle) - a.x * Math.sin(angle),
  }));
  const borner = cle => {
    const min = Math.min(...tournes.map(a => a[cle]));
    const etendue = Math.max(...tournes.map(a => a[cle])) - min;
    return a => (etendue < 0.2 ? 0.5 : (a[cle] - min) / etendue);
  };
  const x = borner('x');
  const y = borner('y');
  return tournes.map(a => ({ x: x(a), y: y(a) }));
};

// Instant du scénario, `h:mm:ss,d`.
MX.instant = ms => {
  const d = Math.floor(ms / 100);
  const deux = x => String(x).padStart(2, '0');
  return `${Math.floor(d / 36000)}:${deux(Math.floor(d / 600) % 60)}:` +
    `${deux(Math.floor(d / 10) % 60)},${d % 10}`;
};
