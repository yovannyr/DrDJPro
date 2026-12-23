# Configuración, ayuda y diagnóstico de errores

## Personalizar decks y biblioteca

Abre Configuración → Todas las configuraciones.... A través de las pestañas Decks, Audio, Mezclador, Biblioteca y vista, Controlador e IA accedes a las distintas secciones. Con Esc o Atrás vuelves a los decks para llegar a la superficie de trabajo.

- Decks. Con el MC4000 conectado, puedes cambiar entre Entrenamiento y Decks virtuales en Vista. Para la cuadrícula de cuantización, primero cargas una pista y activas CUANTIZAR a la derecha en la barra superior. Selecciona la anchura de la cuadrícula para A o B. Con la cuadrícula de beat activa, los cues nuevos se ajustan a la cuadrícula. Iniciar cue en la cuadrícula controla el momento del salto de cue. Ajustar loops alinea los loops automáticos con la cuadrícula.
- Biblioteca y vista. Fluid es la vista predeterminada. En Configuración → Todos los ajustes… → Biblioteca y Vista, Diseño cambia la vista actual. Vista inicial guarda la selección para el próximo inicio. Puedes elegir Clásico, Moderno, Performance o Fluid. Cambiar de vista desde el menú Vista conserva esa selección. A través de las casillas de verificación muestras las columnas de tabla deseadas. Mostrar tonalidad y energía en portadas muestra la tonalidad y la energía directamente en las portadas cuando los datos están disponibles. REMOTO abre la ventana de visualización independiente.

## Manual, atajos de teclado y número de versión

Con F1 o Ayuda → Manual abres el manual incluido sin conexión. Ayuda → Mostrar atajos de teclado abre la lista de comandos del menú agrupados por menú. En Windows y Linux accedes a la lista con Ctrl+F1, en Mac con Cmd+F1. Los atajos también aparecen directamente junto a las entradas del menú.

En Windows, importas archivos de música con Ctrl+O. Para cargar un tema desde la biblioteca, selecciónalo y presiona Mayús+← para el Mesa A o Mayús+→ para el Mesa B. El deck de destino debe estar en pausa. Ayuda → Acerca de DrDJ Pro muestra la versión instalada, por ejemplo, para un informe de error.

## Navegador web en Windows

Desde Vista → Abrir navegador web puedes buscar en páginas web durante la preparación. Para ello, Windows requiere WebView2 a partir de la versión 102. Introduce una dirección HTTPS y confirma con GO o la tecla Intro. ATRÁS y SIGUIENTE navegan por el historial, RECARGAR actualiza la página, INICIO abre de nuevo la página de inicio de Beatport y CERRAR cierra la ventana.

El sonido de la página web se reproduce fuera del mezclador DJ. Iniciar sesión en un sitio de música no carga pistas en los decks. Utiliza archivos de audio locales para los Decks A y B.

## Si un deck está reproduciendo pero no se escucha nada

1. Comprueba si la indicación de tiempo está activa. Sube el fader de canal del deck y coloca el crossfader en el centro para la prueba. Comprueba el volumen en el dispositivo.
2. Abre Ajustes → Salida de audio…. ACTUAL muestra la interfaz activa. Si falta el dispositivo deseado, conéctalo y pulsa ACTUALIZAR.
3. Pausa ambos decks, selecciona el dispositivo y haz clic en APLICAR AHORA. Comprueba si la salida Master coincide con los altavoces conectados. GUARDAR PARA EL PRÓXIMO INICIO guarda la selección para el próximo inicio.

## Archivos faltantes y errores de almacenamiento

Si un título muestra MISSING, conecta primero el disco con la música. Si has movido el archivo, expúlsalo de un deck con EJECTAR si es necesario. Marca la entrada faltante, selecciona Biblioteca → Buscar archivo faltante… y abre el mismo archivo de música en la nueva ubicación. Así, las Crates, Hot Cues y los loops guardados permanecerán asociados al título.

Si la biblioteca informa un error de almacenamiento, verifica el espacio libre y los permisos de escritura en la carpeta de la biblioteca. Haz clic en Reintentar guardar una vez que la carpeta sea de nuevo escribible y lee el mensaje de estado. Con session only, los cambios pueden perderse al salir. Si al iniciar aparece SQLite library recovered from backup, la aplicación ha cargado una copia de seguridad disponible. Comprueba las Crates y Cues editados por última vez.

## Copia de seguridad de la biblioteca antes de una actualización

1. Cierra la aplicación correctamente y copia toda la carpeta de la biblioteca a otra ubicación, incluida la base de datos library.sqlite3 y sus archivos auxiliares. Copia las carpetas de música por separado. La biblioteca hace referencia a los archivos originales.
2. En Windows, encontrarás la carpeta predeterminada en el Explorador a través de %LOCALAPPDATA%\DrDJPro. En Mac es ~/Biblioteca/Application Support/DrDJPro y en Linux normalmente ~/.local/share/DrDJPro. Si has configurado una ubicación de almacenamiento propia, asegúrate de respaldarla.
3. En las publicaciones del proyecto, selecciona el paquete para tu sistema. En Windows, abre el archivo MSI; en Mac, reemplaza la aplicación en Aplicaciones o instala el nuevo paquete DEB en Ubuntu. Inicia la aplicación y carga un tema conocido. Puedes verificar si tu preparación se mantuvo revisando sus cues y su entrada en la Crate.

## Revisar y compartir informes de fallos

Abre Ayuda → Informes de errores… y selecciona el informe con la hora correspondiente. La vista de detalles muestra, entre otras cosas, la versión de la aplicación y la pila de llamadas depurada. Con ACTUALIZAR actualizas la lista. CERRAR deja una decisión pendiente abierta.

- KEEP LOCAL conserva el informe en tu equipo y detiene otros intentos de envío. ELIMINAR LOCAL elimina el informe seleccionado y la imagen de memoria asociada en este equipo.
- Para compartir, ingresa la dirección de un receptor compatible en HTTPS destination y haz clic en GUARDAR CONFIGURACIÓN. ENVIAR TEXTO envía el texto depurado del informe seleccionado. Las imágenes de memoria permanecen locales. Server confirmed confirma la recepción.
- Tras una interrupción de conexión, COLA DE PROCESAMIENTO intenta reenviar los informes ya compartidos. Con Automatically send pending and future text crash reports y GUARDAR CONFIGURACIÓN permites también el envío automático de informes de texto pendientes y futuros. Los informes ya en cola conservan su estado de compartición si desactivas esta opción.

Si reportas un error tú mismo, indica la versión de Ayuda → Acerca de DrDJ Pro, el sistema operativo, el modelo de audio o controlador, y los pasos hasta el error. Describe lo que querías escuchar o ver y lo que realmente ocurrió.

## Prueba de audio e inicio desde la línea de comandos

Para una rápida prueba de audición, puedes reproducir un archivo directamente a través de la salida de audio estándar. Abre PowerShell en Windows en la carpeta de instalación, reemplaza la ruta de ejemplo con tu archivo y ejecuta el siguiente comando.

& ".\Dr. DJ Pro.exe" --play "D:\Musik\Titel A.wav"

- Con --analyze y una ruta de archivo, verificas si el tema es legible sin reproducirlo. La salida indica la frecuencia de muestreo, los canales, la duración, así como los niveles de pico y efectivo. En PowerShell, añade | Out-Host si es necesario para ver los valores medidos en la terminal.
- Con --mix y dos rutas de archivo, reproduces ambos temas simultáneamente a través de la salida de audio estándar. Encierra cada ruta entre comillas individuales separadas por espacios.
- Con --gui abres la interfaz de usuario. Si indicas exactamente dos rutas de archivo después, la aplicación carga el primer tema en A y el segundo en B. Con --demo puedes probar la interfaz simulada sin salida de audio real.
