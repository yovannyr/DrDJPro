# Audio, controlador y pantalla externa

## Configurar altavoces y salida de audio

1. Conecta los altavoces o el amplificador a la salida Master de tu interfaz. Empieza con un volumen bajo. Abre Ajustes → Salida de audio… y haz clic en ACTUALIZAR para que la aplicación muestre los dispositivos disponibles.
2. Selecciona el dispositivo, pausa ambos decks y pulsa APLICAR AHORA. En ACTUAL verás qué dispositivo está activo. GUARDAR PARA EL PRÓXIMO INICIO guardará el dispositivo para el próximo inicio.
3. Configura la salida Master en el par de canales al que están conectados los altavoces. Para una interfaz con cuatro canales y monitoreo separado, selecciona OUT 1/2 para el Master. La señal de monitoreo estará en OUT 3/4. Lo determinante son los canales que la aplicación ofrece para el mismo dispositivo.

La aplicación recuerda el par de salida y la configuración de monitores por cada dispositivo de audio, si el perfil se puede guardar. Solo sesión indica configuraciones que solo son válidas hasta el cierre. Si la interfaz se ha desconectado durante el uso, vuelve a conectarla y selecciona VOLVER A ABRIR ACTUAL.

## Monitoreo de pistas independiente del Master

1. Inicia la pista A en el Master. Baja el fader de canal de B e inicia una segunda pista allí. Utiliza para esta prueba una pista mono o estéreo, para que las salidas adicionales para los auriculares permanezcan libres.
2. Abre Configuración → Auriculares y Cue… o MON en la barra del mezclador y activa CUE B (pre-fader). Gira HEADPHONE LEVEL con cuidado y desplaza el control de mezcla en dirección a CUE. Ahora puedes escuchar la pista B en cue mientras se reproduce A en la instalación.
3. Desliza el control en dirección a MASTER para escuchar la mezcla en curso. Con DIVIDIR CUE escuchas la señal de cue a la izquierda y el Master a la derecha, cada uno en mono. En la posición central escuchas ambos lados. HEADPHONE LEVEL regula el volumen total.

Con Monitor de fuente puedes ver el análisis en curso para Mesa A, Mesa B o Master. Los decks se evalúan antes del fader de canal. En silencio, la ventana muestra valores desconocidos.

## Conectar el Denon DJ MC4000

Conecta el controlador por USB e inicia la app en modo de audio. Mueve un fader de canal y observa el control en la pantalla. En Configuración → Controlador MIDI… MC4000 input + LEDs connected indica que la entrada MIDI y la retroalimentación LED están conectadas. Si la app informa LEDs unavailable, la entrada ya puede estar funcionando.

En caso de problemas de conexión, selecciona RECONECTAR MIDI. Si la app informa varios puertos con el mismo nombre, verifica si el sistema operativo proporciona la entrada MIDI MC4000 de forma inequívoca. Para la reproducción de audio, selecciona el dispositivo de audio por separado en la pestaña Audio.

## Manipular el MC4000 en el set

- Selección de música. Gira el encoder Browse para seleccionar temas o mantén SHIFT para pasos de diez. Una pulsación en el encoder cambia entre temas y crates. ATRÁS muestra los crates. LOAD carga el tema en el deck pausado seleccionado. Con LOAD PREP preparas el tema, con SHIFT+LOAD PREP abres la lista de preparación.
- Instant Doubles. Presiona LOAD en el mismo deck de destino pausado dos veces dentro de 350 milisegundos. En la primera pulsación comienza la carga normal. Con una doble pulsación exitosa, el destino toma el tema, posición, tempo y estado de reproducción del otro deck. Así puedes liberar espacio en el deck actual para el siguiente tema.
- Transporte y Jogwheel. En el deck pausado, CUE establece una entrada temporal y la escucha al mantenerla en pausa. SHIFT+CUE salta al inicio del tema, SHIFT+REPRODUCIR inicia en el Cue temporal. Con VINYL puedes girar el disco tocado para hacer scratch. SHIFT y girar buscan más rápido. Mantén SHIFT+VINYL durante la reproducción para el efecto de retroceso. Al soltarlo, escuchas nuevamente la posición de reproducción normal alcanzada hasta ese momento.
- Tempo. Después de un cambio en la pantalla, mueve el fader Pitch hasta el valor actual. Desde ahí, el fader de hardware toma el control. SHIFT+KEYLOCK cambia el rango de control. Con TONO BEND + o − corriges el tempo mientras mantienes la tecla. SINCRONIZAR hace que un deck siga al otro, SHIFT+SINCRONIZAR rompe el vínculo.
- Loops. AUTO activa el Auto-Loop. Con las teclas para dividir y duplicar cambias su longitud. SHIFT+AUTO establece cuatro compases. Para un loop manual, estableces el inicio con SHIFT y la tecla de dividir, y el final con SHIFT y la tecla de duplicar. Con un loop activo, puedes elegir con IN o OUT el límite para la corrección fina en el Jogwheel.
- Pads. En Classic, el botón MC: HOT CUES o MC: SAMPLER muestra el modo de los cuatro pads de hardware para cada deck. Presiónalo para cambiar. En el modo Hot-Cue, los pads establecen o reproducen los Cues 1 a 4. Con SHIFT borras el punto respectivo. En el modo Sampler, los pads inician las cuatro muestras de la banca compartida. Con SHIFT detienes el clip correspondiente.
- Efectos. Las tres teclas FX activan los espacios de efectos del deck. Mientras en FX la opción Legacy knobs: Wet / Feedback / Time está activa, los tres botones regulan los parámetros de Delay del primer espacio. Desactiva la opción para que cada control cambie la intensidad de su propio espacio de efectos.

## Stems preparados en los decks A y B
Fuera del mezclador, F5 a F8 activan o silencian la voz, la batería, el bajo y el resto en el deck A. Con Solo activo cambian el grupo. F9 recupera el original. Mantén pulsada Mayús para el deck B. Los decks C y D reproducen audio normal.
Suelta todos los pads del DN-MC4000. Selecciona MC en la barra de stems del deck. Los pads 1 a 4 siguen el mismo orden. Pulsa MC ✓ para volver al banco anterior. Comprueba SHIFT, los LED, la reconexión, los auriculares y la salida de PA en el equipo. Sigue pendiente la validación física. Los modos de separación al cargar o bajo demanda requieren autorización del dispositivo.

## Identificar dispositivo USB y cargar perfil HID

Abre Configuración → Controlador MIDI…. En BUSCADOR DE DISPOSITIVOS USB, pulsa ACTUALIZAR y busca el dispositivo mediante la identificación del fabricante y del producto, así como la dirección del bus. LEER CADENAS DEL DISPOSITIVO solicita información adicional. Con ello puedes distinguir, por ejemplo, dos dispositivos con nombres similares.

Para un dispositivo de control HID, selecciona HID, la entrada de dispositivo correspondiente y LOAD MAPPING. Abre el perfil JSON asociado a este dispositivo. Comprueba la denominación en PROFILE y pulsa HABILITAR. Suelta las teclas una vez antes de activar una acción asignada. La app acepta un dispositivo HID activo y bloquea los teclados y ratones del sistema en esta selección. DETENER finaliza el control. LISTA USB vuelve a la lista de dispositivos.

## Mezclar con timecode

El botón AUDIO DVS en BUSCADOR DE DISPOSITIVOS USB aparece en salidas con soporte DVS. Para el control por timecode, conecta el reproductor a la entrada estéreo 1/2 y carga un tema en el deck de destino.

1. Abre AUDIO DVS y selecciona la entrada de audio y la edición de timecode adecuada. Para una señal fónica débil, selecciona Low-level phono signal. OFFSET ms corrige un desfase temporal conocido.
2. Pulsa ARM A o ARM B, inicia el reproductor y observa el estado en el deck correspondiente. Tras una pérdida de señal o una intervención manual en el transporte, debes reactivar el control con ARM. Los cambios en los ajustes de fono, edición y desfase surten efecto en el próximo ARM.
3. DETENER A o DETENER B finaliza el control por timecode para el deck en cuestión. El botón de licencia de xwax muestra la licencia y el origen del componente DVS.

## Segunda pantalla y pads MIDI adicionales

Elige Vista → Abrir pantalla externa (Alt+Mayús+D) para mostrar A, B o ambos decks. Repite el comando para recuperar la barra de controles. Con la ventana abierta, Ctrl+Mayús+D muestra u oculta la barra.

Abre el gestor de preajustes con Alt+Mayús+V. Abre la pantalla si hace falta, elige Visualizer (projectM) y activa un preajuste en directo. En Windows, selecciona el televisor de tu red privada con el prefijo Windows y la indicación DLNA. Inicia el envío y desconecta al terminar. El sonido sigue en el ordenador. El envío requiere FFmpeg con libx264. En Windows se busca primero en PATH y luego en %LOCALAPPDATA%\Microsoft\WinGet\Links\ffmpeg.exe. La aplicación conserva las reglas del cortafuegos.

Con Track, Loop, Cues, Levels, EQ o Crossfader, compón la visualización para tu posición en la mesa. Con 128 x 32, Transport page (32px) cambia a la página de transporte. 128 x 64 ofrece más espacio. CERRAR cierra la visualización, los decks siguen reproduciendo.

Para un controlador de pads MIDI adicional, presiona ACTUALIZAR en la ventana de la pantalla y selecciona el puerto de entrada, Channel, Primera nota y la curva de sensibilidad. OPEN PADS conecta 16 notas consecutivas con los Hot Cues. Si el conteo comienza en 36, las notas 36 a 43 activan los ocho cues de A y las 44 a 51 las de B. Verifica la sensibilidad en la pantalla de estado. Después de los cambios, abre la entrada nuevamente con OPEN PADS. DETENER PADS libera el puerto.
