# librespot-core 0.8.0 (MIT) — parches de Kinamp

Copia de `librespot-core` 0.8.0 de crates.io, enlazada con `[patch.crates-io]` en el
`Cargo.toml` raíz. Único cambio:

- `src/session.rs`, `Session::check_catalogue`: con una cuenta que no es Premium, librespot
  hacía `std::process::exit(1)` desde la tarea de red (al llegar `ProductInfo`), cerrando
  Kinamp entero sin mensaje y en cada arranque mientras hubiese credenciales guardadas. Se
  quita el `exit`; `in_spotify` comprueba el atributo `type` y devuelve un error legible.

- `src/lib.rs`: `pub use connection::AuthenticationError;` (el módulo es privado). Todos los
  `LoginFailed(_)` llegan como `ErrorKind::PermissionDenied`; `in_spotify` solo borra las
  credenciales guardadas con `LoginFailed(ErrorCode::BadCredentials)`, no con `TryAnotherAP`
  agotado, `TravelRestriction`, etc.

Al actualizar librespot: volver a copiar la versión nueva y reaplicar el cambio (buscar
`exit(1)` en `check_catalogue`).
