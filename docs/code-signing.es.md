# Política de firma de código

Última actualización: 16 de diciembre de 2026.

**Las versiones de Kinamp todavía no van firmadas con un certificado de firma de código.** Esta página dirá cuándo empiezan a firmarse y quién emite el certificado. Hasta entonces, SmartScreen de Windows puede avisarle la primera vez que lo abra.

## Qué incluye cada versión

- **Windows:** binarios sin firmar. Las propiedades de cada fichero muestran el autor, la versión y la licencia.
- **macOS (experimental):** firma ad hoc, sin certificado de desarrollador ni notarización.
- **Linux:** sin firma de código.
- **Todas las plataformas:** el SHA-256 de cada zip en `SHA256SUMS.txt` y una atestación de GitHub que lo vincula con el commit del que salió.

## Cómo comprobar una descarga

1. Descargue Kinamp solo desde [GitHub Releases](https://github.com/k0n1m4k1/Kinamp/releases).
2. Compare el zip con `SHA256SUMS.txt`, o compruebe dónde se compiló:

```
gh attestation verify <zip> --repo k0n1m4k1/Kinamp
```

## Cómo se compilan las versiones

GitHub Actions compila cada versión a partir del código público del [repositorio de Kinamp](https://github.com/k0n1m4k1/Kinamp), en un commit etiquetado. No se publica como versión nada compilado en un equipo personal. Las bibliotecas de terceros figuran en `THIRD-PARTY-LICENSES.txt`, dentro de cada zip, y en los [avisos](https://github.com/k0n1m4k1/Kinamp/blob/HEAD/NOTICE.md).

## Responsables

| Función | Miembros |
|---|---|
| Cambios y revisión del código | [@k0n1m4k1](https://github.com/k0n1m4k1) |
| Aprobación de versiones | [@k0n1m4k1](https://github.com/k0n1m4k1) |

Las contribuciones de otras personas se revisan antes de incorporarlas.

## Desinstalar

Kinamp no tiene instalador: [basta con borrar su carpeta](https://kinamp.es/es/manual/instalar-linux-windows/#desinstalar).

## Privacidad

Este programa no transfiere ninguna información a otros sistemas en red salvo que lo pida expresamente el usuario o quien lo instala o maneja. Consulte la [política de privacidad](https://kinamp.es/es/privacidad/).
