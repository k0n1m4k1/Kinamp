//! Carpetas de favoritos de RadioCast: árbol (anidable, ordenable, renombrable) guardado en
//! `radio.toml` junto a los favoritos.
//!
//! Formato: `folders = [{ id, name, parent, auto }]` (orden del vector = orden entre hermanas;
//! `parent = 0` = directamente bajo «Favoritos») y en cada favorito `folder = <id>` (0 = raíz;
//! el orden de `favorites` es el orden manual). Compatibilidad: los ficheros antiguos solo
//! traen `categories` (lista plana) y `category` en cada favorito; [`Store::migrate`] los
//! convierte en carpetas de primer nivel. Al guardar se siguen escribiendo `categories` y
//! `category` (ruta «A / B») para que una versión anterior los vea como categorías.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::Store;

/// Id de la raíz («Favoritos»): no es una carpeta guardada.
pub const ROOT: u32 = 0;
/// Separador de la ruta que se escribe en `category` (compatibilidad).
const PATH_SEP: &str = " / ";
/// Profundidad máxima al recorrer (protección ante ficheros editados a mano).
const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Folder {
    pub id: u32,
    pub name: String,
    /// Carpeta madre (0 = raíz).
    pub parent: u32,
    /// Creada sola al añadir un favorito (por su género): se borra cuando se queda vacía.
    /// Crearla o renombrarla a mano la hace del usuario (`false`) y ya no se borra sola.
    pub auto: bool,
}

impl Store {
    pub fn folder(&self, id: u32) -> Option<&Folder> {
        if id == ROOT { None } else { self.folders.iter().find(|f| f.id == id) }
    }

    fn folder_mut(&mut self, id: u32) -> Option<&mut Folder> {
        if id == ROOT { None } else { self.folders.iter_mut().find(|f| f.id == id) }
    }

    /// Hijas de `parent`, en su orden.
    pub fn children(&self, parent: u32) -> Vec<u32> {
        self.folders.iter().filter(|f| f.parent == parent).map(|f| f.id).collect()
    }

    /// `id` es `anc` o está dentro de ella (la raíz contiene todo).
    pub fn is_within(&self, id: u32, anc: u32) -> bool {
        if anc == ROOT {
            return true;
        }
        let mut cur = id;
        for _ in 0..=self.folders.len() {
            if cur == anc {
                return true;
            }
            match self.folder(cur) {
                Some(f) => cur = f.parent,
                None => return false,
            }
        }
        false
    }

    /// Carpetas en orden de árbol (preorden) con su profundidad (0 = bajo «Favoritos»).
    pub fn tree(&self) -> Vec<(u32, usize)> {
        let mut out = Vec::with_capacity(self.folders.len());
        self.walk(ROOT, 0, &mut out);
        out
    }

    fn walk(&self, parent: u32, depth: usize, out: &mut Vec<(u32, usize)>) {
        for f in self.folders.iter().filter(|f| f.parent == parent) {
            out.push((f.id, depth));
            if depth < MAX_DEPTH {
                self.walk(f.id, depth + 1, out);
            }
        }
    }

    /// Ruta «Música / Jazz» (vacía para la raíz).
    pub fn path(&self, id: u32) -> String {
        let mut parts = Vec::new();
        let mut cur = id;
        while let Some(f) = self.folder(cur) {
            parts.push(f.name.as_str());
            cur = f.parent;
            if parts.len() > MAX_DEPTH {
                break;
            }
        }
        parts.reverse();
        parts.join(PATH_SEP)
    }

    /// Emisoras dentro de `id` (y sus subcarpetas).
    pub fn count_in(&self, id: u32) -> usize {
        self.favorites.iter().filter(|f| self.is_within(f.folder, id)).count()
    }

    /// Convierte el formato antiguo (categorías planas) y sanea ids, madres y ciclos.
    pub fn migrate(&mut self) {
        if self.folders.is_empty() {
            let mut names: Vec<String> = Vec::new();
            for n in self.categories.iter().chain(self.favorites.iter().map(|f| &f.category)) {
                if !n.trim().is_empty() && !names.contains(n) {
                    names.push(n.clone());
                }
            }
            for (i, n) in names.iter().enumerate() {
                self.folders.push(Folder { id: i as u32 + 1, name: n.clone(), parent: ROOT, auto: true });
            }
            for f in &mut self.favorites {
                f.folder = names.iter().position(|n| *n == f.category).map_or(ROOT, |i| i as u32 + 1);
            }
        }
        // Ids nulos o repetidos → nuevos.
        let mut seen = HashSet::new();
        let mut next = self.folders.iter().map(|f| f.id).max().unwrap_or(0).saturating_add(1);
        for f in &mut self.folders {
            if f.id == ROOT || !seen.insert(f.id) {
                f.id = next;
                seen.insert(next);
                next += 1;
            }
            if f.name.trim().is_empty() {
                f.name = "?".into();
            }
        }
        // Madre inexistente o ciclo → raíz.
        for i in 0..self.folders.len() {
            let (id, p) = (self.folders[i].id, self.folders[i].parent);
            if p != ROOT && (!seen.contains(&p) || self.is_within(p, id) || !self.reaches_root(p)) {
                self.folders[i].parent = ROOT;
            }
        }
        for f in &mut self.favorites {
            if f.folder != ROOT && !seen.contains(&f.folder) {
                f.folder = ROOT;
            }
        }
    }

    /// Subiendo por las madres se llega a la raíz (sin ciclos).
    fn reaches_root(&self, id: u32) -> bool {
        let mut cur = id;
        for _ in 0..=self.folders.len() {
            match self.folder(cur) {
                Some(f) => cur = f.parent,
                None => return cur == ROOT,
            }
        }
        false
    }

    /// `base`, o «base (2)», «base (3)»… si ya hay una hermana con ese nombre.
    fn unique_name(&self, parent: u32, base: &str, except: u32) -> String {
        let taken = |n: &str| self.folders.iter().any(|f| f.parent == parent && f.id != except && f.name.to_lowercase() == n.to_lowercase());
        if !taken(base) {
            return base.to_string();
        }
        (2..).map(|i| format!("{base} ({i})")).find(|n| !taken(n)).unwrap_or_default()
    }

    /// Carpeta nueva (del usuario) al final de `parent`. Devuelve su id.
    pub fn new_folder(&mut self, parent: u32, name: &str) -> u32 {
        let parent = if self.folder(parent).is_some() { parent } else { ROOT };
        let id = self.folders.iter().map(|f| f.id).max().unwrap_or(0) + 1;
        let name = self.unique_name(parent, name.trim(), 0);
        self.folders.push(Folder { id, name, parent, auto: false });
        id
    }

    /// Renombra (nombre vacío = no cambia). Devuelve el nombre final.
    pub fn rename_folder(&mut self, id: u32, name: &str) -> Option<String> {
        let name = name.trim();
        let parent = self.folder(id)?.parent;
        if name.is_empty() {
            return None;
        }
        let name = self.unique_name(parent, name, id);
        let f = self.folder_mut(id)?;
        f.name = name.clone();
        f.auto = false;
        Some(name)
    }

    /// Borra la carpeta: sus emisoras y subcarpetas pasan a la madre (las subcarpetas, en
    /// el sitio que ocupaba). Devuelve cuántas emisoras se movieron.
    pub fn delete_folder(&mut self, id: u32) -> usize {
        let Some(parent) = self.folder(id).map(|f| f.parent) else { return 0 };
        let kids: Vec<Folder> = self.folders.iter().filter(|f| f.parent == id).cloned().map(|mut f| {
            f.parent = parent;
            f
        }).collect();
        let old = std::mem::take(&mut self.folders);
        for f in old {
            if f.id == id {
                self.folders.extend(kids.iter().cloned());
            } else if f.parent != id {
                self.folders.push(f);
            }
        }
        let mut n = 0;
        for f in self.favorites.iter_mut().filter(|f| f.folder == id) {
            f.folder = parent;
            n += 1;
        }
        n
    }

    /// Mueve la carpeta dentro de `parent`, antes de la hermana `before` (o al final).
    /// No se puede meter una carpeta dentro de sí misma ni de sus descendientes.
    pub fn move_folder(&mut self, id: u32, parent: u32, before: Option<u32>) -> bool {
        if self.folder(id).is_none() || (parent != ROOT && self.folder(parent).is_none()) || self.is_within(parent, id) || before == Some(id) {
            return false;
        }
        let i = self.folders.iter().position(|f| f.id == id).unwrap_or(0);
        let mut f = self.folders.remove(i);
        f.parent = parent;
        f.name = self.unique_name(parent, &f.name, id);
        let at = before.and_then(|b| self.folders.iter().position(|x| x.id == b && x.parent == parent)).unwrap_or(self.folders.len());
        self.folders.insert(at, f);
        true
    }

    /// Sube (`d < 0`) o baja la carpeta entre sus hermanas.
    pub fn folder_step(&mut self, id: u32, d: i8) -> bool {
        let Some(parent) = self.folder(id).map(|f| f.parent) else { return false };
        let sib = self.children(parent);
        let Some(p) = sib.iter().position(|&s| s == id) else { return false };
        let q = p as i64 + d.signum() as i64;
        if q < 0 || q >= sib.len() as i64 {
            return false;
        }
        let a = self.folders.iter().position(|f| f.id == id).unwrap_or(0);
        let b = self.folders.iter().position(|f| f.id == sib[q as usize]).unwrap_or(0);
        self.folders.swap(a, b);
        true
    }

    /// Mueve emisoras (por URL) a `folder`. `place` = (URL de referencia, después): además
    /// las coloca juntas, en su orden, antes o después de esa emisora; sin `place` conservan
    /// su posición. Devuelve cuántas se movieron.
    pub fn move_stations(&mut self, urls: &[String], folder: u32, place: Option<(&str, bool)>) -> usize {
        let folder = if self.folder(folder).is_some() { folder } else { ROOT };
        let mut n = 0;
        for f in self.favorites.iter_mut().filter(|f| urls.contains(&f.url)) {
            f.folder = folder;
            n += 1;
        }
        if let Some((target, after)) = place.filter(|(t, _)| !urls.iter().any(|u| u == t)) {
            let (moved, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.favorites).into_iter().partition(|f| urls.contains(&f.url));
            self.favorites = rest;
            let at = self.favorites.iter().position(|f| f.url == target).map_or(self.favorites.len(), |i| i + after as usize);
            self.favorites.splice(at..at, moved);
        }
        n
    }

    /// Carpeta automática con ese nombre (si ya existe una con el mismo nombre en cualquier
    /// nivel, esa). Nombre vacío = raíz.
    pub fn auto_folder(&mut self, name: &str) -> u32 {
        let name = name.trim();
        if name.is_empty() {
            return ROOT;
        }
        let low = name.to_lowercase();
        if let Some(f) = self.folders.iter().find(|f| f.name.to_lowercase() == low) {
            return f.id;
        }
        let id = self.folders.iter().map(|f| f.id).max().unwrap_or(0) + 1;
        self.folders.push(Folder { id, name: name.into(), parent: ROOT, auto: true });
        id
    }

    /// Quita las carpetas automáticas vacías (sin emisoras ni subcarpetas).
    pub fn prune_auto(&mut self) {
        loop {
            let empty: Vec<u32> = self
                .folders
                .iter()
                .filter(|f| f.auto && !self.favorites.iter().any(|s| s.folder == f.id) && !self.folders.iter().any(|c| c.parent == f.id))
                .map(|f| f.id)
                .collect();
            if empty.is_empty() {
                break;
            }
            self.folders.retain(|f| !empty.contains(&f.id));
        }
    }

    /// Rellena `categories` y `category` (formato antiguo) a partir de las carpetas.
    pub fn sync_legacy(&mut self) {
        self.categories = self.tree().into_iter().map(|(id, _)| self.path(id)).collect();
        let paths: Vec<String> = self.favorites.iter().map(|f| self.path(f.folder)).collect();
        for (f, p) in self.favorites.iter_mut().zip(paths) {
            f.category = p;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Station;
    use super::*;

    fn st(name: &str, cat: &str) -> Station {
        Station { name: name.into(), url: format!("http://x/{name}"), category: cat.into(), ..Default::default() }
    }

    fn names(s: &Store) -> Vec<String> {
        s.tree().into_iter().map(|(id, d)| format!("{}{}", "-".repeat(d), s.folder(id).unwrap().name)).collect()
    }

    fn order(s: &Store) -> Vec<&str> {
        s.favorites.iter().map(|f| f.name.as_str()).collect()
    }

    /// Un `radio.toml` antiguo (categorías planas) se lee y se convierte sin perder nada.
    #[test]
    fn migrates_old_format() {
        let old = r#"
categories = ["Jazz", "Rock"]

[[favorites]]
name = "A"
url = "http://x/A"
category = "Jazz"

[[favorites]]
name = "B"
url = "http://x/B"
category = "Pop"

[[favorites]]
name = "C"
url = "http://x/C"
"#;
        let mut s: Store = toml::from_str(old).unwrap();
        s.migrate();
        assert_eq!(names(&s), ["Jazz", "Rock", "Pop"]);
        let id = |n: &str| s.folders.iter().find(|f| f.name == n).unwrap().id;
        assert_eq!(s.favorites[0].folder, id("Jazz"));
        assert_eq!(s.favorites[1].folder, id("Pop"));
        assert_eq!(s.favorites[2].folder, ROOT);
        assert!(s.folders.iter().all(|f| f.auto));
        // Ida y vuelta con el formato nuevo: igual, y con las categorías antiguas al día.
        s.sync_legacy();
        let back: Store = toml::from_str(&toml::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.folders, s.folders);
        assert_eq!(back.favorites, s.favorites);
        assert_eq!(back.categories, ["Jazz", "Rock", "Pop"]);
        let mut again = back.clone();
        again.migrate();
        assert_eq!(again.folders, s.folders, "migrar un fichero nuevo no cambia nada");
    }

    #[test]
    fn repairs_bad_ids_and_cycles() {
        let mut s = Store {
            folders: vec![
                Folder { id: 1, name: "A".into(), parent: 2, auto: false },
                Folder { id: 2, name: "B".into(), parent: 1, auto: false },
                Folder { id: 2, name: "C".into(), parent: 99, auto: false },
                Folder { id: 0, name: "".into(), parent: 0, auto: false },
            ],
            favorites: vec![Station { folder: 77, ..st("X", "") }],
            ..Default::default()
        };
        s.migrate();
        let ids: HashSet<u32> = s.folders.iter().map(|f| f.id).collect();
        assert_eq!(ids.len(), 4, "ids únicos y no nulos");
        assert!(!ids.contains(&ROOT));
        assert_eq!(s.tree().len(), 4, "todas alcanzables desde la raíz (sin ciclos)");
        assert_eq!(s.favorites[0].folder, ROOT);
    }

    #[test]
    fn create_rename_nest_delete() {
        let mut s = Store::default();
        let music = s.new_folder(ROOT, "Música");
        let jazz = s.new_folder(music, "Jazz");
        let jazz2 = s.new_folder(music, "jazz");
        assert_eq!(s.folder(jazz2).unwrap().name, "jazz (2)", "nombres únicos entre hermanas");
        assert_eq!(s.rename_folder(jazz2, "Blues").as_deref(), Some("Blues"));
        assert_eq!(s.rename_folder(jazz2, "  "), None);
        assert_eq!(s.path(jazz), "Música / Jazz");
        s.favorites = vec![st("A", ""), st("B", ""), st("C", "")];
        s.move_stations(&[String::from("http://x/A"), String::from("http://x/C")], jazz, None);
        assert_eq!(s.count_in(music), 2);
        assert_eq!(s.count_in(ROOT), 3);
        // Borrar «Música»: Jazz y Blues suben a la raíz en su sitio; sus emisoras, también.
        let news = s.new_folder(ROOT, "Noticias");
        s.favorites[1].folder = music;
        assert_eq!(s.delete_folder(music), 1);
        assert_eq!(names(&s), ["Jazz", "Blues", "Noticias"]);
        assert_eq!(s.favorites[1].folder, ROOT);
        assert_eq!(s.favorites[0].folder, jazz);
        let _ = news;
    }

    #[test]
    fn move_and_reorder_folders() {
        let mut s = Store::default();
        let a = s.new_folder(ROOT, "A");
        let b = s.new_folder(ROOT, "B");
        let c = s.new_folder(ROOT, "C");
        assert!(s.move_folder(c, ROOT, Some(a)));
        assert_eq!(names(&s), ["C", "A", "B"]);
        assert!(s.move_folder(a, b, None));
        assert_eq!(names(&s), ["C", "B", "-A"]);
        assert!(!s.move_folder(b, a, None), "no dentro de su propia descendiente");
        assert!(!s.move_folder(b, b, None), "ni dentro de sí misma");
        assert!(s.folder_step(b, -1));
        assert_eq!(names(&s), ["B", "-A", "C"]);
        assert!(!s.folder_step(b, -1), "ya es la primera");
        assert!(s.folder_step(b, 1));
        assert_eq!(names(&s), ["C", "B", "-A"]);
        assert!(s.is_within(a, b) && !s.is_within(b, a) && s.is_within(a, ROOT));
    }

    #[test]
    fn move_stations_places_them() {
        let mut s = Store { favorites: vec![st("A", ""), st("B", ""), st("C", ""), st("D", "")], ..Default::default() };
        let f = s.new_folder(ROOT, "F");
        s.move_stations(&[String::from("http://x/A"), String::from("http://x/B")], f, Some(("http://x/D", true)));
        assert_eq!(order(&s), ["C", "D", "A", "B"]);
        s.move_stations(&[String::from("http://x/B")], ROOT, Some(("http://x/C", false)));
        assert_eq!(order(&s), ["B", "C", "D", "A"]);
        assert_eq!(s.favorites[0].folder, ROOT);
        assert_eq!(s.favorites[3].folder, f);
        // Soltar sobre sí misma: no cambia el orden.
        s.move_stations(&[String::from("http://x/C")], ROOT, Some(("http://x/C", false)));
        assert_eq!(order(&s), ["B", "C", "D", "A"]);
    }

    #[test]
    fn auto_folders_are_pruned_user_ones_kept() {
        let mut s = Store::default();
        let rock = s.auto_folder("Rock");
        assert_eq!(s.auto_folder("rock"), rock, "mismo nombre = misma carpeta");
        let mine = s.new_folder(ROOT, "Mías");
        s.prune_auto();
        assert_eq!(names(&s), ["Mías"]);
        let rock = s.auto_folder("Rock");
        s.favorites.push(Station { folder: rock, ..st("A", "") });
        s.prune_auto();
        assert_eq!(names(&s), ["Mías", "Rock"]);
        s.rename_folder(rock, "Rock clásico");
        s.favorites.clear();
        s.prune_auto();
        assert_eq!(names(&s), ["Mías", "Rock clásico"], "renombrada = del usuario");
        let _ = mine;
    }
}
