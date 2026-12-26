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
  const duree = entete.duration_ms;
  const pas = MX.pas(duree, maxIntervalles);
  const nombre = Math.max(1, Math.ceil(duree / pas));
  const sens = () => ({
    octets: new Array(nombre).fill(0),
    perdues: new Array(nombre).fill(0),
    refusees: new Array(nombre).fill(0),
  });
  const serie = () => ({ t: [], v: [] });
  const trace = {
    noms: entete.nodes,
    duree,
    pas,
    nombre,
    manquantes: entete.nodes.map(serie),
    detenues: entete.nodes.map(serie),
    liens: entete.links.map(l => ({
      nom: l.name, a: l.a, b: l.b, coupures: [], sens: [sens(), sens()],
    })),
    resultat: null,
  };
  const poser = (s, t, v) => { s.t.push(t); s.v.push(v); };
  for (let i = 1; i < lignes.length; i++) {
    const e = JSON.parse(lignes[i]);
    const lien = trace.liens[e.link];
    const trafic = () => lien.sens[e.dir === 'forward' ? 0 : 1];
    const rang = () => Math.min(nombre - 1, Math.floor(e.t_ms / pas));
    switch (e.type) {
      case 'journal':
        poser(trace.manquantes[e.node], e.t_ms, e.missing);
        poser(trace.detenues[e.node], e.t_ms, e.held);
        break;
      case 'sent': trafic().octets[rang()] += e.len; break;
      case 'lost':
      case 'lost_asleep': trafic().perdues[rang()] += 1; break;
      case 'dropped': trafic().refusees[rang()] += 1; break;
      case 'cut': lien.coupures.push([e.t_ms, duree]); break;
      case 'restore': lien.coupures[lien.coupures.length - 1][1] = e.t_ms; break;
      case 'result': trace.resultat = e; break;
    }
  }
  if (trace.resultat === null) throw new Error('trace tronquée : pas de ligne « result »');
  return trace;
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
    const borne = c === colonnes - 1 ? Infinity : debut + (c + 1) * largeur;
    while (i < serie.t.length && serie.t[i] < borne) {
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
      coupe: l.coupures.some(([de, a]) => de <= t && (t < a || a === trace.duree)),
      sens: l.sens.map(s => ({
        octets: s.octets[rang], perdues: s.perdues[rang], refusees: s.refusees[rang],
      })),
    })),
  };
};

// Bandes de coupure, sans recouvrement : chacune nomme les liens coupés pendant toute sa durée.
MX.bandes = liens => {
  const bornes = [...new Set(liens.flatMap(l => l.coupures.flat()))].sort((x, y) => x - y);
  return bornes.slice(1).map((fin, i) => ({
    debut: bornes[i],
    fin,
    noms: liens.filter(l => l.coupures.some(([de, a]) => de <= bornes[i] && fin <= a))
      .map(l => l.nom),
  })).filter(b => b.noms.length > 0);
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
