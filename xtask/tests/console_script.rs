//! `console.sh` et `console-distant.sh` avec de faux `ssh`, `cargo`, `curl` et `flock`. Le faux
//! `ssh` exécute la partie distante sur place ; `git` est le vrai, redirigé vers un dépôt local.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// Large : sous Git Bash, avec toute la suite en parallèle, un lancement peut dépasser la minute.
/// Les faux programmes vivent plus longtemps, pour ne pas s'éteindre seuls pendant une attente.
const DEADLINE: Duration = Duration::from_secs(300);
const URL: &str = "http://127.0.0.1:8448/";
const COPY: &str = "home/mx-console-copie";

/// Processus dont l'environnement porte le `ETAT` passé en `$0` : ceux de ce banc seulement.
const PROCESSES: &str = r#"
for environ in $(grep -lsxzF "ETAT=$0" /proc/[0-9]*/environ); do
    proc=${environ%/environ}
    stat=$(cat "$proc/stat" 2>/dev/null) || continue
    set -- ${stat##*) }
    echo "  ${proc#/proc/} $2 $3 $(tr '\0\n' '  ' <"$proc/cmdline" 2>/dev/null)"
done
"#;

const FAKE_SSH: &str = r#"#!/usr/bin/env bash
echo $$ >>"$ETAT/pids"
if [ -e "$ETAT/injoignable" ]; then
    echo "ssh: connect to host: Connection timed out" >&2
    exit 255
fi
for a; do
    if [ "$a" = -N ]; then
        printf '%s\n' "$*" >>"$ETAT/ssh"
        [ ! -e "$ETAT/tunnel-refuse" ] || exit 255
        echo $$ >"$ETAT/tunnel"
        exec sleep 600
    fi
    commande=$a
done
printf '%s\n' "${*%"$commande"}" >>"$ETAT/ssh"
# La partie distante ne voit ni le `cargo` ni le dossier personnel de la machine de test.
distant="$(cd "$ETAT/../bin" && pwd):$(dirname "$(command -v git)"):/usr/bin:/bin"
while read -r _; do [ -e "$ETAT/coupure" ] || echo; done |
    HOME="$(cd "$ETAT/../home" && pwd)" PATH="$distant" bash -c "$commande"
"#;

/// Supprime, puis ne rend jamais la main après un fichier `alive` : `cleanup` reste bloqué.
const STUCK_RM: &str = r#"#!/usr/bin/env sh
/bin/rm "$@" || exit
case "$*" in
*/alive) echo $$ >>"$ETAT/pids"; exec sleep 600 ;;
esac
"#;

const FAKE_CARGO: &str = r#"#!/usr/bin/env sh
echo $$ >>"$ETAT/pids"
echo "$*" >>"$ETAT/cargo"
[ ! -e "$ETAT/echec" ] || { echo "error: could not compile" >&2; exit 101; }
if [ -e "$ETAT/lent" ]; then
    # Le fils écrit son PID une fois démarré : sous Git Bash, un signal reçu pendant `exec` se perd.
    sh -c 'echo $$ >>"$ETAT/pids"; echo "$PPID $$" >"$ETAT/compilation"
        for _ in $(seq 600); do sleep 1; done' &
    wait
fi
mkdir -p "$CARGO_TARGET_DIR/release"
cp "$ETAT/../bin/serveur" "$CARGO_TARGET_DIR/release/mx-console"
chmod +x "$CARGO_TARGET_DIR/release/mx-console"
"#;

const FAKE_SERVER: &str = r#"#!/usr/bin/env sh
echo $$ >>"$ETAT/pids"
echo $$ >"$ETAT/serveur"
echo "$*" >"$ETAT/serveur-arguments"
[ ! -e "$ETAT/tetu" ] || trap '' TERM
echo "http://127.0.0.1:41000/"
exec sleep 600
"#;

const FAKE_CURL: &str = r#"#!/usr/bin/env sh
[ ! -e "$ETAT/port-occupe" ] || exit 0
[ ! -e "$ETAT/sonde-bloquee" ] || { echo $$ >>"$ETAT/pids"; : >"$ETAT/sonde"; exec sleep 600; }
[ -e "$ETAT/tunnel" ] || exit 7
[ ! -e "$ETAT/muet" ] || exit 52
"#;

const FAKE_FLOCK: &str = "#!/usr/bin/env sh\n[ ! -e \"$ETAT/verrou\" ]\n";
const FAKE_OPENER: &str = "#!/usr/bin/env sh\necho \"$*\" >>\"$ETAT/navigateur\"\n";

fn posix(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

fn write(root: &Path, path: &str, content: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().expect("parent")).expect("répertoire");
    fs::write(path, content).expect("écriture");
}

fn read(root: &Path, path: &str) -> String {
    fs::read_to_string(root.join(path)).unwrap_or_default()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.autocrlf=false"])
        .args(args)
        .output()
        .expect("lancement de git");
    assert!(
        output.status.success(),
        "git {args:?} : {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn bash(root: &Path, script: &str) -> Command {
    let mut command = Command::new("bash");
    command
        .current_dir(root)
        // Sous Windows, un `PATH` donné fait chercher `bash` dans `PATH`, donc pas celui de WSL.
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("ETAT", posix(&root.join("etat")))
        .env("GIT_CONFIG_GLOBAL", posix(&root.join("gitconfig")))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .args(["-c", script]);
    command
}

fn shell(root: &Path, script: &str) -> bool {
    bash(root, script).status().expect("bash").success()
}

fn within(limit: Duration, done: impl Fn() -> bool) -> bool {
    let start = Instant::now();
    while !done() {
        if start.elapsed() >= limit {
            return false;
        }
        sleep(Duration::from_millis(100));
    }
    true
}

/// Un dépôt d'origine (branches `main` et `essai`), un dossier personnel d'hôte vide et les faux
/// programmes.
struct Bench(PathBuf);

impl Bench {
    fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("console-{name}"));
        if root.exists() {
            // Les objets `git` sont en lecture seule.
            shell(Path::new("."), &format!("rm -rf '{}'", posix(&root)));
        }
        for (path, content) in [
            ("bin/ssh", FAKE_SSH),
            ("bin/cargo", FAKE_CARGO),
            ("bin/serveur", FAKE_SERVER),
            ("bin/curl", FAKE_CURL),
            ("bin/flock", FAKE_FLOCK),
            ("bin/cmd", FAKE_OPENER),
            ("bin/xdg-open", FAKE_OPENER),
            ("source/.gitignore", "/tools/mx-console/target\n"),
            ("source/tools/mx-console/Cargo.toml", "base\n"),
            ("etat/pids", ""),
        ] {
            write(&root, path, content);
        }
        fs::create_dir_all(root.join("home")).expect("dossier personnel");
        let origin = posix(&root.join("origine.git"));
        write(
            &root,
            "gitconfig",
            &format!(
                "[core]\n\tautocrlf = false\n[url \"{origin}\"]\n\tinsteadOf = \
                 https://github.com/Alex59270/mx-mesh.git\n"
            ),
        );
        let source = root.join("source");
        git(&source, &["init", "-q", "-b", "main"]);
        git(&source, &["add", "-A"]);
        git(&source, &["commit", "-q", "-m", "base"]);
        git(&source, &["checkout", "-q", "-b", "essai"]);
        write(&source, "essai.txt", "essai\n");
        git(&source, &["add", "-A"]);
        git(&source, &["commit", "-q", "-m", "essai"]);
        git(&source, &["checkout", "-q", "main"]);
        git(&root, &["clone", "-q", "--bare", "source", "origine.git"]);
        assert!(shell(&root, "chmod +x bin/*"));
        Self(root)
    }

    fn flag(&self, name: &str) {
        write(&self.0, &format!("etat/{name}"), "");
    }

    fn start(&self, args: &[&str], envs: &[(&str, &str)]) -> Run<'_> {
        for file in ["code", "sortie", "erreurs", "tunnel", "serveur"] {
            let _ = fs::remove_file(self.0.join("etat").join(file));
        }
        // Le `TMPDIR` du script, propre au banc : son dossier de travail s'y retrouve.
        let tmp = self.0.join("tmp");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).expect("répertoire temporaire");
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/console.sh");
        let child = bash(
            &self.0,
            r#"PATH="$PWD/bin:$PATH"; export PATH
               # Aucun test ne doit atteindre un vrai navigateur.
               for opener in cmd xdg-open; do
                   [ "$(command -v $opener)" = "$PWD/bin/$opener" ] || {
                       echo "ouverture non remplacée : $opener" >etat/erreurs; echo 99 >etat/code; exit
                   }
               done
               echo $$ >etat/lanceur
               set -m
               [ ! -e etat/int-ignore ] || trap '' INT
               sh "$0" "$@" >etat/sortie 2>etat/erreurs & echo $! >etat/script
               wait $!; echo $? >etat/code"#,
        )
        .arg(posix(&script))
        .args(args)
        .env_remove("MX_CONSOLE_HOST")
        .env_remove("MX_CONSOLE_PORT")
        // La machine de test chargée espace les signes de vie.
        .env("MX_CONSOLE_DELAI", "120")
        .env("TMPDIR", posix(&tmp))
        .env_remove("MX_CONSOLE_ATTENTE")
        .env_remove("MX_CONSOLE_SANS_PAGE")
        .envs(envs.iter().copied())
        .spawn()
        .expect("lancement de bash");
        Run {
            bench: self,
            child,
            int: None,
        }
    }

    fn refused(&self, args: &[&str], envs: &[(&str, &str)]) -> (i32, String) {
        self.start(args, envs).end()
    }

    fn alive(&self, pid: &str) -> bool {
        shell(&self.0, &format!("kill -0 {}", pid.trim()))
    }

    fn head(&self) -> String {
        git(&self.0.join(COPY), &["rev-parse", "HEAD"])
    }

    fn origin(&self, branch: &str) -> String {
        git(&self.0.join("origine.git"), &["rev-parse", branch])
    }
}

/// Un `console.sh` en cours dans son propre groupe de processus ; tout est tué à la sortie.
struct Run<'a> {
    bench: &'a Bench,
    child: Child,
    int: Option<Output>,
}

impl Run<'_> {
    fn wait_for(&self, what: &str, done: impl Fn() -> bool) {
        self.wait_within(DEADLINE, what, done)
            .unwrap_or_else(|report| panic!("{report}"));
    }

    fn wait_within(
        &self,
        limit: Duration,
        what: &str,
        done: impl Fn() -> bool,
    ) -> Result<(), String> {
        if within(limit, done) {
            return Ok(());
        }
        Err(format!(
            "attente dépassée : {what}\n{}{}",
            self.diagnosis(),
            self.output()
        ))
    }

    fn output(&self) -> String {
        read(&self.bench.0, "etat/sortie") + &read(&self.bench.0, "etat/erreurs")
    }

    fn ready(&self) {
        self.wait_for("adresse", || {
            read(&self.bench.0, "etat/sortie").contains(URL)
        });
    }

    /// Ce que fait Ctrl-C : `INT` au groupe de processus entier.
    fn interrupt(&mut self) {
        // L'échec de `kill` ne fait pas échouer le test : sous Git Bash il échoue quand un membre
        // du groupe est en train de finir. Un signal perdu ferait dépasser l'attente de `end`.
        let kill = bash(&self.bench.0, "LC_ALL=C; kill -INT -- -$(cat etat/script)")
            .stderr(Stdio::piped())
            .output()
            .expect("bash");
        self.int = Some(kill);
    }

    fn work_dirs(&self) -> impl Iterator<Item = PathBuf> {
        fs::read_dir(self.bench.0.join("tmp"))
            .expect("répertoire temporaire")
            .flatten()
            .map(|entry| entry.path())
    }

    fn heartbeats(&self) -> bool {
        self.work_dirs().any(|work| work.join("alive").exists())
    }

    /// Où en est le script quand une attente échoue. L'état est relevé avant la liste des
    /// processus, plus lente.
    fn diagnosis(&self) -> String {
        let root = &self.bench.0;
        let alive = self.heartbeats();
        let code = read(root, "etat/code");
        let case = if code.ends_with('\n') {
            &format!("script terminé, code {}", code.trim())
        } else if !self.bench.alive(&read(root, "etat/script")) {
            "script mort sans `etat/code` : défaut du lanceur du test"
        } else if alive && self.int.is_none() {
            "script vivant et `alive` présent : aucun signal envoyé"
        } else if alive {
            "script vivant et `alive` présent : signal non reçu ou non traité"
        } else if self.work_dirs().next().is_none() {
            "script vivant sans dossier de travail : arrêt pas commencé ou déjà fini, \
             `alive` ne dit rien"
        } else {
            "script vivant et `alive` absent : arrêt bloqué, défaut de console.sh"
        };
        let kill = self.int.as_ref().map_or("non envoyé".to_owned(), |kill| {
            let error = String::from_utf8_lossy(&kill.stderr);
            let error = match error.trim() {
                "" => "aucune",
                error => error,
            };
            let code = kill
                .status
                .code()
                .map_or("aucun".to_owned(), |c| c.to_string());
            format!("code {code}, erreur : {error}")
        });
        let alive = if alive { "présent" } else { "absent" };
        let processes = bash(root, PROCESSES)
            .arg(posix(&root.join("etat")))
            .env_remove("ETAT")
            .stdout(Stdio::piped())
            .output()
            .expect("bash");
        format!(
            "cas reconnu : {case}\nkill -INT : {kill}\nalive : {alive}\n\
             processus du banc (PID PPID PGID commande) :\n{}",
            String::from_utf8_lossy(&processes.stdout),
        )
    }

    fn end(&mut self) -> (i32, String) {
        self.end_within(DEADLINE)
            .unwrap_or_else(|report| panic!("{report}"))
    }

    fn end_within(&mut self, limit: Duration) -> Result<(i32, String), String> {
        self.wait_within(limit, "fin du script", || {
            read(&self.bench.0, "etat/code").ends_with('\n')
        })?;
        let code = read(&self.bench.0, "etat/code");
        let code = code.trim().parse().expect("code");
        Ok((code, read(&self.bench.0, "etat/erreurs")))
    }

    fn stop(&mut self) -> (i32, String) {
        self.interrupt();
        self.end()
    }
}

impl Drop for Run<'_> {
    fn drop(&mut self) {
        shell(
            &self.bench.0,
            "kill -KILL -- -$(cat etat/script) 2>/dev/null; kill -KILL $(cat etat/pids) 2>/dev/null",
        );
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn des_valeurs_avec_des_caracteres_du_shell_sont_refusees_avant_ssh() {
    let bench = Bench::new("refus");
    for branch in ["a;b", "$(reboot)", "a b", "-x", "a|b", "a&b", "a*", "été"] {
        let (code, errors) = bench.refused(&[branch], &[]);
        assert_eq!(code, 2, "{branch} : {errors}");
        assert!(errors.contains("branche"), "{errors}");
    }
    for host in ["-oProxyCommand=x", "a;b", "a b", "$(x)"] {
        let (code, errors) = bench.refused(&[], &[("MX_CONSOLE_HOST", host)]);
        assert_eq!(code, 2, "{host} : {errors}");
        assert!(errors.contains("MX_CONSOLE_HOST"), "{errors}");
    }
    for name in ["MX_CONSOLE_PORT", "MX_CONSOLE_DELAI", "MX_CONSOLE_ATTENTE"] {
        let (code, errors) = bench.refused(&[], &[(name, "8;id")]);
        assert_eq!(code, 2, "{name} : {errors}");
        assert!(errors.contains(name), "{errors}");
    }
    for (name, value) in [
        ("MX_CONSOLE_PORT", "0"),
        ("MX_CONSOLE_PORT", "65536"),
        ("MX_CONSOLE_DELAI", "1"),
        ("MX_CONSOLE_SANS_PAGE", "0"),
        ("MX_CONSOLE_SANS_PAGE", "oui"),
    ] {
        let (code, errors) = bench.refused(&[], &[(name, value)]);
        assert_eq!(code, 2, "{name}={value} : {errors}");
        assert!(errors.contains(name), "{errors}");
    }
    let (code, errors) = bench.refused(&["main", "essai"], &[]);
    assert_eq!(code, 2, "{errors}");
    assert!(errors.contains("une seule branche"), "{errors}");
    assert_eq!(read(&bench.0, "etat/ssh"), "");
}

#[test]
fn la_console_sert_la_branche_par_le_tunnel_puis_ctrl_c_arrete_tout() {
    let bench = Bench::new("nominal");
    let mut run = bench.start(&["essai"], &[]);
    run.ready();
    assert_eq!(bench.head(), bench.origin("essai"));
    run.wait_for("navigateur", || {
        read(&bench.0, "etat/navigateur").contains(URL)
    });
    let server = read(&bench.0, "etat/serveur");
    assert!(bench.alive(&server));
    assert_eq!(read(&bench.0, "etat/serveur-arguments"), "--port 0\n");
    let calls = read(&bench.0, "etat/ssh");
    for option in [
        "ServerAliveInterval=10",
        "ExitOnForwardFailure=yes",
        "-L 127.0.0.1:8448:127.0.0.1:41000 dell",
    ] {
        assert!(calls.contains(option), "{option} : {calls}");
    }
    assert!(read(&bench.0, "etat/cargo").contains("build --release --locked"));
    let (code, errors) = run.stop();
    assert_eq!(code, 130, "{errors}");
    assert!(!bench.alive(&server), "serveur distant resté lancé");
    drop(run);

    let mut again = bench.start(&[], &[("MX_CONSOLE_PORT", "9000")]);
    again.wait_for("second lancement", || {
        read(&bench.0, "etat/sortie").contains("http://127.0.0.1:9000/")
    });
    assert_eq!(bench.head(), bench.origin("main"));
    assert_eq!(again.stop().0, 130);
}

#[test]
fn sans_page_l_adresse_est_affichee_et_rien_n_est_ouvert() {
    let bench = Bench::new("sans-page");
    let mut run = bench.start(&[], &[("MX_CONSOLE_SANS_PAGE", "1")]);
    run.ready();
    assert_eq!(run.stop().0, 130);
    assert_eq!(read(&bench.0, "etat/navigateur"), "");
}

#[test]
fn un_hote_injoignable_est_dit() {
    let bench = Bench::new("injoignable");
    bench.flag("injoignable");
    let (code, errors) = bench.refused(&[], &[]);
    assert_eq!(code, 255, "{errors}");
    assert!(errors.contains("injoignable ou connexion"), "{errors}");
}

#[test]
fn un_port_local_occupe_est_dit_avant_toute_connexion() {
    let bench = Bench::new("port");
    bench.flag("port-occupe");
    let (code, errors) = bench.refused(&[], &[]);
    assert_eq!(code, 1, "{errors}");
    assert!(errors.contains("port local 8448"), "{errors}");
    assert_eq!(read(&bench.0, "etat/ssh"), "");
}

#[test]
fn une_branche_inconnue_est_dite_et_rien_n_est_compile() {
    let bench = Bench::new("inconnue");
    let (code, errors) = bench.refused(&["absente"], &[]);
    assert_eq!(code, 1, "{errors}");
    assert!(errors.contains("branche inconnue"), "{errors}");
    assert_eq!(read(&bench.0, "etat/cargo"), "");
}

#[test]
fn un_echec_de_compilation_est_dit_et_rien_ne_reste_lance() {
    let bench = Bench::new("echec");
    bench.flag("echec");
    let (code, errors) = bench.refused(&[], &[]);
    assert_eq!(code, 101, "{errors}");
    assert!(errors.contains("could not compile"), "{errors}");
    assert!(errors.contains("compilation"), "{errors}");
    assert_eq!(read(&bench.0, "etat/serveur"), "");
}

#[test]
fn un_hote_sans_cargo_est_dit() {
    let bench = Bench::new("sans-cargo");
    fs::remove_file(bench.0.join("bin/cargo")).expect("faux cargo");
    let (code, errors) = bench.refused(&[], &[]);
    assert_eq!(code, 1, "{errors}");
    assert!(errors.contains("cargo introuvable"), "{errors}");
}

#[test]
fn un_cargo_absent_du_path_est_pris_dans_le_dossier_personnel() {
    let bench = Bench::new("cargo-personnel");
    fs::create_dir_all(bench.0.join("home/.cargo/bin")).expect("répertoire");
    fs::rename(
        bench.0.join("bin/cargo"),
        bench.0.join("home/.cargo/bin/cargo"),
    )
    .expect("déplacement");
    assert!(shell(&bench.0, "chmod +x home/.cargo/bin/cargo"));
    let mut run = bench.start(&[], &[]);
    run.ready();
    assert_eq!(run.stop().0, 130);
}

#[test]
fn un_depot_injoignable_depuis_l_hote_est_dit() {
    let bench = Bench::new("sans-depot");
    let origin = bench.0.join("origine.git");
    let away = bench.0.join("ailleurs.git");
    fs::rename(&origin, &away).expect("déplacement");
    let (code, errors) = bench.refused(&[], &[]);
    assert_eq!(code, 1, "{errors}");
    assert!(errors.contains("clonage impossible"), "{errors}");

    fs::rename(&away, &origin).expect("retour");
    let mut run = bench.start(&[], &[]);
    run.ready();
    run.stop();
    drop(run);
    fs::rename(&origin, &away).expect("déplacement");
    let (code, errors) = bench.refused(&[], &[]);
    assert_eq!(code, 1, "{errors}");
    assert!(errors.contains("dépôt injoignable"), "{errors}");
}

#[test]
fn un_tunnel_refuse_ou_ferme_arrete_aussi_le_serveur() {
    let bench = Bench::new("tunnel");
    bench.flag("tunnel-refuse");
    let (code, errors) = bench.refused(&[], &[]);
    assert_eq!(code, 1, "{errors}");
    assert!(errors.contains("pas pu s'ouvrir"), "{errors}");
    assert!(!bench.alive(&read(&bench.0, "etat/serveur")));
    fs::remove_file(bench.0.join("etat/tunnel-refuse")).expect("drapeau");

    let mut run = bench.start(&[], &[]);
    run.ready();
    let server = read(&bench.0, "etat/serveur");
    assert!(shell(&bench.0, "kill $(cat etat/tunnel)"));
    let (code, errors) = run.end();
    assert_eq!(code, 1, "{errors}");
    assert!(errors.contains("tunnel s'est fermé"), "{errors}");
    assert!(!bench.alive(&server));
}

#[test]
fn ctrl_c_ne_rend_la_main_qu_une_fois_l_hote_nettoye_meme_si_le_serveur_resiste() {
    let bench = Bench::new("tetu");
    bench.flag("tetu");
    let mut run = bench.start(&[], &[]);
    run.ready();
    let server = read(&bench.0, "etat/serveur");
    assert_eq!(run.stop().0, 130);
    assert!(!bench.alive(&server), "serveur distant resté lancé");
}

#[test]
fn un_arret_demande_au_script_arrete_aussi_le_serveur() {
    let bench = Bench::new("term");
    let mut run = bench.start(&[], &[]);
    run.ready();
    let server = read(&bench.0, "etat/serveur");
    assert!(shell(&bench.0, "kill -TERM $(cat etat/script)"));
    assert_eq!(run.end().0, 143);
    assert!(!bench.alive(&server), "serveur distant resté lancé");
}

#[test]
fn un_script_tue_seul_arrete_le_serveur_distant_et_le_tunnel() {
    let bench = Bench::new("tue");
    let mut run = bench.start(&[], &[]);
    run.ready();
    let server = read(&bench.0, "etat/serveur");
    let tunnel = read(&bench.0, "etat/tunnel");
    // Le script seul, pas son groupe. Le délai du banc (120 s) exclut un arrêt par silence.
    assert!(shell(&bench.0, "kill -KILL $(cat etat/script)"));
    assert_eq!(run.end().0, 137);
    let killed = Instant::now();
    run.wait_for("arrêt du serveur et du tunnel", || {
        !bench.alive(&server) && !bench.alive(&tunnel)
    });
    assert!(killed.elapsed() < Duration::from_secs(60));
}

#[test]
fn une_copie_modifiee_n_est_pas_touchee() {
    let bench = Bench::new("modifiee");
    let copy = bench.0.join(COPY);
    let mut run = bench.start(&[], &[]);
    run.ready();
    run.stop();
    drop(run);
    let refused = |what: &str| {
        let before = bench.head();
        let (code, errors) = bench.refused(&["essai"], &[]);
        assert_eq!(code, 1, "{what} : {errors}");
        assert!(errors.contains("modifiée"), "{what} : {errors}");
        assert_eq!(bench.head(), before, "{what}");
    };

    write(&copy, "tools/mx-console/Cargo.toml", "retouche\n");
    refused("fichier suivi");
    assert_eq!(read(&copy, "tools/mx-console/Cargo.toml"), "retouche\n");
    git(&copy, &["checkout", "-q", "."]);

    write(&copy, "note.txt", "à garder\n");
    refused("fichier non suivi");
    assert_eq!(read(&copy, "note.txt"), "à garder\n");

    git(&copy, &["add", "note.txt"]);
    git(&copy, &["commit", "-q", "-m", "local"]);
    refused("commit local détaché");
    git(&copy, &["branch", "-f", "gardee"]);
    git(&copy, &["checkout", "-q", "--detach", "origin/main"]);
    refused("commit sur une branche locale");
}

#[test]
fn une_branche_reecrite_sur_le_depot_n_est_pas_prise_pour_un_commit_local() {
    let bench = Bench::new("reecrite");
    let mut run = bench.start(&["essai"], &[]);
    run.ready();
    run.stop();
    drop(run);
    let source = bench.0.join("source");
    git(&source, &["checkout", "-q", "essai"]);
    git(&source, &["commit", "-q", "--amend", "-m", "reecrit"]);
    git(&source, &["push", "-q", "-f", "../origine.git", "essai"]);
    for _ in 0..2 {
        let mut again = bench.start(&["essai"], &[]);
        again.ready();
        assert_eq!(bench.head(), bench.origin("essai"));
        again.stop();
    }
}

#[test]
fn un_dossier_qui_n_est_pas_la_copie_de_la_console_n_est_pas_touche() {
    let bench = Bench::new("etranger");
    write(&bench.0, &format!("{COPY}/a-moi.txt"), "à garder\n");
    let check = |what: &str| {
        let (code, errors) = bench.refused(&[], &[]);
        assert_eq!(code, 1, "{what} : {errors}");
        assert!(errors.contains("pas la copie"), "{what} : {errors}");
        assert_eq!(read(&bench.0, &format!("{COPY}/a-moi.txt")), "à garder\n");
    };
    check("dossier quelconque");
    git(&bench.0.join(COPY), &["init", "-q"]);
    check("dépôt sans marque");
    git(&bench.0.join(COPY), &["config", "mx.console", "true"]);
    check("autre origine");
}

#[test]
fn une_copie_deja_utilisee_est_dite() {
    let bench = Bench::new("verrou");
    bench.flag("verrou");
    let (code, errors) = bench.refused(&[], &[]);
    assert_eq!(code, 1, "{errors}");
    assert!(errors.contains("déjà la copie"), "{errors}");
    assert_eq!(read(&bench.0, "etat/cargo"), "");
}

#[cfg(unix)]
#[test]
fn deux_lancements_simultanes_le_second_est_refuse() {
    let bench = Bench::new("simultanes");
    fs::remove_file(bench.0.join("bin/flock")).expect("faux flock");
    let other = Bench::new("simultanes-second");
    let mut first = bench.start(&[], &[]);
    first.ready();
    // Même dossier personnel d'hôte, état de test distinct.
    fs::remove_file(other.0.join("bin/flock")).expect("faux flock");
    fs::remove_dir(other.0.join("home")).expect("dossier personnel");
    std::os::unix::fs::symlink(bench.0.join("home"), other.0.join("home")).expect("lien");
    let (code, errors) = other.refused(&[], &[]);
    assert_eq!(code, 1, "{errors}");
    assert!(errors.contains("déjà la copie"), "{errors}");
    assert_eq!(first.stop().0, 130);
}

#[test]
fn sans_signe_de_vie_le_serveur_distant_s_arrete() {
    let bench = Bench::new("silence");
    let run = bench.start(&[], &[("MX_CONSOLE_DELAI", "20")]);
    run.ready();
    let server = read(&bench.0, "etat/serveur");
    sleep(Duration::from_secs(25));
    assert!(bench.alive(&server), "arrêté malgré le signe de vie");
    bench.flag("coupure");
    run.wait_for("arrêt du serveur", || !bench.alive(&server));
    run.wait_for("message", || {
        read(&bench.0, "etat/erreurs").contains("signe de vie")
    });
}

#[test]
fn ctrl_c_pendant_la_compilation_ne_laisse_ni_cargo_ni_son_fils() {
    let bench = Bench::new("compilation-ctrl-c");
    bench.flag("lent");
    let mut run = bench.start(&[], &[]);
    run.wait_for("compilation", || {
        read(&bench.0, "etat/compilation").ends_with('\n')
    });
    let (code, errors) = run.stop();
    assert_eq!(code, 130, "{errors}{}", run.diagnosis());
    let pids = read(&bench.0, "etat/compilation");
    run.wait_for("arrêt de la compilation", || {
        pids.split_whitespace().all(|pid| !bench.alive(pid))
    });
}

#[test]
fn un_silence_pendant_la_compilation_arrete_cargo_et_son_fils() {
    let bench = Bench::new("compilation-silence");
    bench.flag("lent");
    let run = bench.start(&[], &[("MX_CONSOLE_DELAI", "20")]);
    run.wait_for("compilation", || {
        read(&bench.0, "etat/compilation").ends_with('\n')
    });
    bench.flag("coupure");
    let pids = read(&bench.0, "etat/compilation");
    run.wait_for("arrêt de la compilation", || {
        pids.split_whitespace().all(|pid| !bench.alive(pid))
    });
}

#[test]
fn une_adresse_n_est_annoncee_que_si_le_serveur_repond() {
    let bench = Bench::new("muet");
    bench.flag("muet");
    let (code, errors) = bench.refused(&[], &[("MX_CONSOLE_ATTENTE", "3")]);
    assert_eq!(code, 1, "{errors}");
    assert!(errors.contains("ne répond pas"), "{errors}");
    assert!(!read(&bench.0, "etat/sortie").contains("http"));
    assert!(!bench.alive(&read(&bench.0, "etat/serveur")));
    assert_eq!(read(&bench.0, "etat/navigateur"), "");
}

#[test]
fn un_serveur_qui_s_arrete_termine_le_script_avec_un_code_non_nul() {
    let bench = Bench::new("serveur-mort");
    let mut run = bench.start(&[], &[]);
    run.ready();
    let server = read(&bench.0, "etat/serveur");
    assert!(shell(&bench.0, &format!("kill {}", server.trim())));
    let (code, errors) = run.end();
    assert_ne!(code, 0, "{errors}");
    assert!(errors.contains("session distante"), "{errors}");
}

#[test]
fn un_script_sourd_a_ctrl_c_est_dit_signal_non_traite() {
    let bench = Bench::new("diag-signal");
    // Un `INT` ignoré à l'entrée d'un shell ne peut plus être intercepté.
    bench.flag("int-ignore");
    let mut run = bench.start(&[], &[]);
    run.ready();
    let mut outsider = bash(
        &bench.0,
        "echo $$ >>etat/pids; echo $$ >etat/etranger; exec sleep 600",
    )
    .env("ETAT", "ailleurs")
    .spawn()
    .expect("bash");
    run.wait_for("étranger", || {
        read(&bench.0, "etat/etranger").ends_with('\n')
    });
    run.interrupt();
    let report = run
        .end_within(Duration::from_secs(2))
        .expect_err("script arrêté malgré INT ignoré");
    for expected in [
        "cas reconnu : script vivant et `alive` présent : signal non reçu ou non traité\n",
        "kill -INT : code ",
        "alive : présent\n",
    ] {
        assert!(report.contains(expected), "{expected} : {report}");
    }
    for pid in [
        read(&bench.0, "etat/script"),
        read(&bench.0, "etat/serveur"),
    ] {
        let line = format!("\n  {} ", pid.trim());
        assert!(report.contains(&line), "{line} : {report}");
    }
    let line = format!("\n  {} ", read(&bench.0, "etat/etranger").trim());
    assert!(!report.contains(&line), "{line} : {report}");
    drop(run);
    let _ = outsider.wait();
}

#[test]
fn un_arret_qui_ne_finit_pas_est_dit_defaut_de_console_sh() {
    let bench = Bench::new("diag-arret");
    write(&bench.0, "bin/rm", STUCK_RM);
    assert!(shell(&bench.0, "chmod +x bin/rm"));
    let mut run = bench.start(&[], &[]);
    run.ready();
    run.interrupt();
    run.wait_for("suppression de alive", || !run.heartbeats());
    let report = run
        .end_within(Duration::from_secs(1))
        .expect_err("script fini malgré `rm` bloqué");
    for expected in [
        "cas reconnu : script vivant et `alive` absent : arrêt bloqué, défaut de console.sh\n",
        "kill -INT : code ",
        "alive : absent\n",
    ] {
        assert!(report.contains(expected), "{expected} : {report}");
    }
    let script = format!("\n  {} ", read(&bench.0, "etat/script").trim());
    assert!(report.contains(&script), "{script} : {report}");
}

#[test]
fn un_script_mort_sans_code_est_dit_defaut_du_lanceur() {
    let bench = Bench::new("diag-lanceur");
    let mut run = bench.start(&[], &[]);
    run.ready();
    let script = read(&bench.0, "etat/script");
    // Le lanceur d'abord : il ne doit pas écrire `etat/code`.
    assert!(shell(&bench.0, "kill -KILL $(cat etat/lanceur)"));
    shell(&bench.0, "kill -KILL -- -$(cat etat/script)");
    run.wait_for("mort du script", || !bench.alive(&script));
    // D'autres membres du groupe peuvent finir après lui : viser un PID absent fait échouer `kill`.
    write(&bench.0, "etat/script", "99999999\n");
    run.interrupt();
    let report = run
        .end_within(Duration::from_secs(1))
        .expect_err("code écrit sans lanceur");
    for expected in [
        "cas reconnu : script mort sans `etat/code` : défaut du lanceur du test\n",
        "kill -INT : code 1, erreur : ",
        "No such process\n",
    ] {
        assert!(report.contains(expected), "{expected} : {report}");
    }
}

#[test]
fn un_script_bloque_sans_dossier_de_travail_n_accuse_pas_l_arret() {
    let bench = Bench::new("diag-sonde");
    bench.flag("sonde-bloquee");
    let mut run = bench.start(&[], &[]);
    run.wait_for("sonde", || bench.0.join("etat/sonde").exists());
    let report = run
        .end_within(Duration::from_secs(1))
        .expect_err("script fini malgré la sonde bloquée");
    for expected in [
        "cas reconnu : script vivant sans dossier de travail : arrêt pas commencé ou déjà fini, \
         `alive` ne dit rien\n",
        "kill -INT : non envoyé\n",
        "alive : absent\n",
    ] {
        assert!(report.contains(expected), "{expected} : {report}");
    }
}

#[test]
fn sans_signal_envoye_le_diagnostic_n_en_dit_aucun_perdu() {
    let bench = Bench::new("diag-sans-signal");
    let mut run = bench.start(&[], &[]);
    run.ready();
    let report = run
        .end_within(Duration::from_secs(1))
        .expect_err("script fini sans signal");
    for expected in [
        "cas reconnu : script vivant et `alive` présent : aucun signal envoyé\n",
        "kill -INT : non envoyé\n",
    ] {
        assert!(report.contains(expected), "{expected} : {report}");
    }
}

#[test]
fn une_attente_depassee_apres_la_fin_du_script_donne_son_code() {
    let bench = Bench::new("diag-termine");
    let mut run = bench.start(&[], &[]);
    run.ready();
    assert_eq!(run.stop().0, 130);
    let report = run
        .wait_within(Duration::from_secs(1), "arrêt de la compilation", || false)
        .expect_err("attente sans fin réussie");
    for expected in [
        "attente dépassée : arrêt de la compilation\n",
        "cas reconnu : script terminé, code 130\n",
        "kill -INT : code ",
    ] {
        assert!(report.contains(expected), "{expected} : {report}");
    }
}
