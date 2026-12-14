# Paquetes de idioma de Kinamp

Los textos de la interfaz se escriben en español en el código (`tr("…")`, `trf!("…", …)`,
`n_("…")`) y esa cadena es la **clave** de la traducción. `en.toml` (inglés) se incrusta en el
ejecutable con `include_str!`; cualquier otro idioma es un paquete externo que se carga sin
recompilar.

## Dónde se buscan

1. `<carpeta del ejecutable>/lang/<código>.toml`
2. `<carpeta de configuración>/lang/<código>.toml` (gana sobre el anterior, clave a clave)

`<código>` es el nombre del fichero en minúsculas (`fr`, `pt-br`, `de`…). Un `en.toml` o
`es.toml` externo corrige o amplía el inglés incrustado o los textos en español.

## Formato

```toml
[language]
name = "Français"   # nombre que se muestra en Preferencias → General → Idioma
fallback = "en"     # opcional: idioma de reserva ("" = español). Por defecto, "en"

[strings]
# clave = texto original en español (exacto, con mayúsculas, «» y …); valor = traducción
"Preferencias…" = "Préférences…"
"Cambio automático cada {} s" = "Changement automatique toutes les {} s"
"{} emisoras FM ({} con nombre RDS)" = "{1} avec nom RDS sur {0} stations FM"
"Espacio" = "Espace"
```

- Valor vacío o clave ausente: se usa el idioma de reserva y, si tampoco está, el español.
- **Huecos**: `{}` toma el siguiente argumento; `{0}`, `{1}`… reordenan. Formato opcional tras
  `:` (`{:.1}`, `{:+.2}`, `{:02}`, `{:>4}`). Mantenga el mismo número de huecos que la clave.
- **Mensajes del visor** (en MAYÚSCULAS, p. ej. `"LISTA GUARDADA"`): tradúzcalos también en
  mayúsculas (se ven en la marquesina con la fuente de mapa de bits del skin).
- **Menús**: la clave es el texto sin el atajo (`"Abrir ficheros…"`); las teclas del atajo
  se traducen una a una (`"Supr"`, `"Espacio"`, `"Retroceso"`). `Ctrl`, `Alt`, `Shift` y
  `F1`… no se traducen.
- Los textos de los plugins (nombre, descripción, etiquetas y ayudas de sus ajustes, opciones
  de las listas) usan la misma tabla.

## Crear o actualizar un idioma

```bash
python tools/i18n/extract.py --template fr          # crea/completa crates/kinamp-app/lang/fr.toml
python tools/i18n/extract.py --template fr --out "%APPDATA%/Kinamp/lang/fr.toml"
```

La plantilla lleva todas las claves con el valor vacío (o el ya traducido) y el inglés en un
comentario encima. Copie el fichero a una de las carpetas de arriba y elija el idioma en
Preferencias → General.

## Mantenimiento (desarrolladores)

```bash
python tools/i18n/extract.py            # informe: claves sin traducir en en.toml y sobrantes
python tools/i18n/extract.py --update   # reescribe en.toml (nuevas con "", quita sobrantes)
```

El test `i18n::tests::en_covers_all_keys` (`cargo test -p kinamp-app`) falla si `en.toml` no
traduce todas las claves del código o si una traducción cambia el número de huecos.
