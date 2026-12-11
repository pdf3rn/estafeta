<img src="crates/estafeta-gpui/assets/icon/estafeta-128.png" width="96" alt="Ícono de Estafeta">

# Estafeta

Cliente de APIs de escritorio, alternativa a Postman, hecho en Rust.
La interfaz usa **GPUI** (el framework con aceleración por GPU del editor Zed)
a través de `gpui-kit` / `gpui-component`. No usa navegador embebido ni
recolector de basura.

![Petición enviada](docs/captura-peticion.png)

Con el tema claro (se cambia con el botón de sol o luna arriba a la derecha):

![Tema claro](docs/captura-modo-claro.png)

## Qué incluye

**Peticiones**
- Métodos GET, POST, PUT, PATCH, DELETE, HEAD y OPTIONS.
- URL con params sincronizados en las dos direcciones.
- Encabezados, cada uno se puede activar o desactivar.
- Cuerpo: raw (JSON, texto, XML, HTML, JavaScript), x-www-form-urlencoded,
  form-data (con archivos usando `@ruta`), binario y GraphQL.
- Autorización: Bearer, Basic, API Key (encabezado o query) y "heredar"
  de la colección o carpeta.
- Varias pestañas, envío con Ctrl+Enter, cancelar un envío en curso.
- Copiar como cURL.

**Respuesta**
- Estado, tiempo total, tiempo al primer byte, tamaño y versión HTTP.
- Cuerpo con formato (JSON indentado), encabezados, cookies y la petición
  tal como salió (con las variables ya reemplazadas).
- Copiar o guardar la respuesta en un archivo. Las binarias se detectan.

**WebSocket**
- Conectar a `ws://` o `wss://` con encabezados, autorización y params.
- Enviar texto, guardar mensajes frecuentes y reenviarlos con un toque.
- Registro de mensajes enviados y recibidos con la hora, más el código y el
  motivo de cierre.

![WebSocket](docs/captura-websocket.png)

**gRPC**
- Lista de métodos pedida al servidor (reflexión) o leída de archivos `.proto`.
- Los cuatro tipos de llamada: unaria, stream del servidor, stream del
  cliente (un arreglo JSON, un mensaje por elemento) y bidireccional.
- Mensajes en JSON con un ejemplo armado a partir del esquema.
- Metadatos, autorización, TLS (`grpcs://`) y código de estado con su nombre,
  metadatos de respuesta y trailers.

![gRPC](docs/captura-grpc.png)

**Scripts y pruebas**
- Script "antes de enviar" y script de pruebas en cada petición, con la misma
  API `pm` de Postman: `pm.test`, `pm.expect`, `pm.response.to.have.status`,
  `pm.response.json()`, `pm.environment.set`, `pm.collectionVariables`,
  `pm.globals`, `pm.variables`, `pm.request.headers.upsert`,
  `pm.execution.skipRequest` y más. También la API vieja (`tests["..."]`,
  `postman.setEnvironmentVariable`, `responseBody`).
- Scripts a nivel de colección y de carpeta, que corren antes que los de la
  petición, igual que en Postman.
- Resultados en la pestaña **Pruebas** de la respuesta: cada prueba con su
  error, las variables que se guardaron y la consola (`console.log`).
- Las variables que guarda un script quedan en el entorno o la colección, así
  se pueden encadenar peticiones (por ejemplo, un login que guarda el token).
- Menú de fragmentos con los casos más comunes y resaltado de sintaxis para
  JavaScript y JSON.
- Se importan y exportan con las colecciones de Postman.
- El motor es [Boa](https://boajs.dev), escrito en Rust, con límites para que
  un bucle infinito no cuelgue la app.

![Scripts y pruebas](docs/captura-pruebas.png)

**Organización**
- Colecciones con carpetas, variables y autorización propias.
- Entornos y variables globales; `{{variable}}` en URL, encabezados, cuerpo
  y autorización. Variables dinámicas: `{{$guid}}`, `{{$timestamp}}`,
  `{{$isoTimestamp}}`, `{{$randomInt}}`, `{{$randomBoolean}}`.
- Historial de envíos.
- Ejecutar una colección entera y ver el resultado de cada petición y de
  sus pruebas, con varias vueltas y un archivo de datos CSV o JSON (una fila
  por vuelta, disponible en `pm.iterationData` y como `{{variable}}`).
  Las de gRPC se ejecutan; las de WebSocket se saltean.
- Importar colecciones y entornos de Postman (v2.0 y v2.1) y comandos cURL.
- Exportar colecciones al formato de Postman v2.1 (ese formato no tiene
  WebSocket ni gRPC, así que esas peticiones quedan afuera del archivo).
- Cookies que se mantienen entre peticiones, como en Postman.
- Ajustes: tiempo máximo, proxy, verificación TLS, seguir redirecciones.
  El proxy (o `HTTPS_PROXY` / `NO_PROXY` del sistema) vale también para
  WebSocket y gRPC.
- Tema oscuro y claro.
- Ícono propio en la ventana y el menú de aplicaciones, e íconos en pestañas,
  botones y menús.

**Terminal** (`estafeta-cli`): mismas funciones de envío para scripts y CI.

## Cómo compilar

Requiere un Rust estable reciente (probado con 1.100; `rustup update stable`).

En Linux hacen falta las bibliotecas de desarrollo de xkbcommon y un driver
Vulkan (cualquier GPU moderna lo tiene):

```bash
sudo apt install libxkbcommon-dev libxkbcommon-x11-dev libvulkan1 mesa-vulkan-drivers
```

Probado en Linux. GPUI también corre en macOS y Windows, pero ahí todavía no lo probé.

```bash
cargo build --release
```

Los binarios quedan en `target/release/`:

- `estafeta`: la aplicación de escritorio.
- `estafeta-cli`: la herramienta de terminal.

### Instalar en Linux con ícono y acceso en el menú

```bash
cargo build --release
./packaging/linux/instalar.sh
```

Copia el binario a `~/.local/bin`, el ícono a `~/.local/share/icons` y el
archivo `.desktop` a `~/.local/share/applications`, así Estafeta aparece en el
menú de aplicaciones y en la barra de tareas con su ícono. No pide permisos de
administrador. La ventana también trae el ícono adentro, así que en X11 se ve
aunque no lo instales.

Los íconos están en `crates/estafeta-gpui/assets/icon/`: el original en SVG,
PNG de 16 a 512 px y un `.ico` para Windows.

## Uso de la aplicación

```bash
./target/release/estafeta
```

Atajos: Ctrl+Enter envía, Ctrl+S guarda, Ctrl+T abre pestaña, Ctrl+W la
cierra (Cmd en macOS).

Los datos (colecciones, entornos, historial, ajustes) se guardan en un solo
archivo `workspace.json`:

- Linux: `~/.local/share/estafeta/`
- macOS: `~/Library/Application Support/dev.estafeta.estafeta/`
- Windows: `%APPDATA%\estafeta\estafeta\data\`

La variable `ESTAFETA_DATA_DIR` permite usar otra carpeta.

## Uso de la terminal

```bash
# Petición simple
estafeta-cli send https://api.ejemplo.com/usuarios -i

# POST con encabezado, cuerpo y variables de un entorno de Postman
estafeta-cli send '{{base}}/usuarios' -X POST \
  -H 'Content-Type: application/json' -d '{"nombre":"Ana"}' \
  -e entorno.postman_environment.json --var base=https://api.ejemplo.com

# Ejecutar un comando cURL tal cual
estafeta-cli curl "curl -u ana:secreto https://api.ejemplo.com/me" -i

# Ejecutar una colección (archivo de Postman o nombre de una guardada).
# -e acepta un archivo de entorno o el nombre de uno guardado en la app.
estafeta-cli run coleccion.postman_collection.json -e entorno.json --bail
estafeta-cli run "API de prueba" -e Local

# Tres vueltas con datos de un CSV, guardando cómo quedó el entorno
estafeta-cli run coleccion.json -e entorno.json -d datos.csv \
  --export-environment entorno-final.json
estafeta-cli run coleccion.json -n 3 -q

# Una petición con scripts propios
estafeta-cli send https://api.ejemplo.com/me \
  --pre-script antes.js --test-script pruebas.js

# WebSocket: mandar mensajes y esperar 2 segundos las respuestas
estafeta-cli ws wss://eco.ejemplo.com/chat -H 'Authorization: Bearer xyz' \
  -m 'hola' -m '{"tipo":"ping"}' -w 2

# WebSocket interactivo: cada línea que escribas se envía
estafeta-cli ws ws://localhost:8080/chat -i

# gRPC: listar métodos por reflexión, ver un ejemplo de mensaje y llamar
estafeta-cli grpc localhost:50051
estafeta-cli grpc localhost:50051 demo.v1.Saludos/Saludar --describe
estafeta-cli grpc grpcs://api.ejemplo.com demo.v1.Saludos/Saludar \
  -d '{"nombre":"Ana"}' -H 'authorization: Bearer xyz'

# gRPC sin reflexión, con los .proto
estafeta-cli grpc localhost:50052 demo.v1.Saludos/Sumar \
  --proto demo.proto -I protos/ -d '[{"valor":10},{"valor":32}]'

# Cualquier comando a través de un proxy
estafeta-cli --proxy http://proxy.local:3128 grpc servidor:50051
```

Sale con código 0 si todo respondió bien, 1 si hubo un estado 4xx o 5xx (o
un código gRPC distinto de OK, o falló alguna prueba) y 2 si hubo un error de red o de formato.
`-k` desactiva la verificación de certificados en todos los comandos.

## Estructura

```
crates/
  estafeta-core   modelo, variables, cliente HTTP, WebSocket, gRPC, Postman, cURL, guardado
  estafeta-gpui   aplicación de escritorio (GPUI)
  estafeta-cli    herramienta de terminal
packaging/linux   archivo .desktop e instalador con el ícono
```

`cargo test -p estafeta-core` corre las pruebas del núcleo.

## Tipografía e íconos

Los íconos de la interfaz son de [Lucide](https://lucide.dev) (licencia ISC).
El ícono de la app usa la flecha de envío de Lucide sobre un fondo propio.

La app trae adentro la tipografía Inter (archivos en
`crates/estafeta-gpui/assets/fonts`), así se ve igual en cualquier sistema.
Inter se distribuye con la licencia SIL Open Font License 1.1, incluida en
`crates/estafeta-gpui/assets/fonts/OFL.txt`.

## Pendiente

- `pm.sendRequest` y `require` de bibliotecas dentro de los scripts.
- Editar en la app los scripts de una carpeta (se importan y corren, pero
  por ahora solo se editan los de la colección y los de cada petición).
- SSE (eventos del servidor) y Socket.IO.
- Elegir certificados de cliente (TLS mutuo) para gRPC y WebSocket.
- Mover y reordenar peticiones arrastrando en el árbol.
- Generar código en otros lenguajes además de cURL.
- Sincronización entre equipos.
