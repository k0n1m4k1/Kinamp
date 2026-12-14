# librespot-core 0.8.0 (MIT) con un parche

Copia de `librespot-core` 0.8.0 de crates.io. Único cambio: la constante `config::OS`
(`std::env::consts::OS`, fija al compilar) pasa a ser `config::os()`, leída una vez de
`KINAMP_SPOTIFY_OS` (por defecto la del sistema), y `os_version()` devuelve "30" para
`android` y "17" para `ios`, los valores que el propio código de librespot documenta como
válidos. El resto de la simulación de Android (handshake como Linux, client-token con datos
de Android y hash cash) ya está en librespot.
