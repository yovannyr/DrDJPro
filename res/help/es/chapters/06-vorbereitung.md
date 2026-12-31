# Analizar y preparar títulos

## Determinar tempo, tonalidad y energía
Abre Biblioteca → Analizar biblioteca o haz clic en Analizar archivos. DrDJ Pro cambia a Preparar y procesa todos los títulos de la biblioteca disponibles que tengan un análisis faltante o fallido, así como una estimación de energía ausente. La barra de progreso muestra el estado. Cancel interrumpe el proceso. Con Reanalizar todo recalculas los valores para todas las grabaciones disponibles.
Selecciona un título en Preparar. Junto a la forma de onda, verás la estimación de BPM, la tonalidad en notación Camelot y la corrección de nivel recomendada en dB. La columna Energy va de 1 (tranquilo) a 10 (impulsivo). Unavailable indica un valor que el análisis no pudo determinar. Percussive / tonal separa la representación de la energía rítmica y tonal. Onda regular vuelve a la forma de onda normal.

## Marcar cambios de sección como Hot Cues
Selecciona un título analizado y haz clic en Añadir marcadores de frase. La app coloca sugerencias para cambios de sección en ranuras Hot Cue libres. Verifica los puntos al preescuchar. Las sugerencias utilizan una cuadrícula de beats 4/4 constante guardada o, si no hay ninguna, el tempo analizado. En una cuadrícula guardada con cambios de compás, cambios de tempo o marcadores de warp, debes colocar los Hot Cues manualmente.

## Decidir entre medio y doble tempo
Si un título podría tener aproximadamente 70 u 140 BPM según la interpretación, abre la función Comparar BPM en Preparar. Selecciona secuencialmente los dos valores de BPM y compara las barras de compás con los puntos de inicio. A través de una salida de auriculares separada, escucharás un fragmento con señal de compás. Aplicar cuadrícula guarda la interpretación elegida. Con Bloquear cuadrícula proteges la cuadrícula guardada. Desbloquear cuadrícula la libera para cambios.
En BPM / key info puedes consultar, en caso de discrepancias, de dónde proviene el valor: de las etiquetas del archivo, del análisis o del catálogo.

## Confirmar manualmente el tono y la energía
Abre para el título seleccionado Cover labels / Piano. Introduce en Camelot un tono como 8A y en Energy tu valoración entre 1 y 10. Para comprobar el tono, selecciona en Start (s) un pasaje adecuado. Con Root escuchas la nota fundamental, con Chord el acorde en la salida de auriculares independiente. Stop finaliza la vista previa.
Save guarda tus datos. La valoración propia de la energía tiene prioridad incluso después de un nuevo análisis. Restablecer clave restaura el tono analizado. Activa en Columns la opción Show key and energy on covers para mostrar las etiquetas de portada disponibles.

## Escuchar zonas saturadas
Abre en Preparar para el título seleccionado Comprobación de clip. Tras el escaneo, puedes elegir un pasaje sospechoso de la lista. Compara Original y Processed en la salida de auriculares independiente 3/4 con el volumen ajustado. Si te gusta el procesamiento, selecciona con Export WAV copy una carpeta de destino para un archivo WAV separado.

## Utilizar modelos de beat y stems opcionales
Un Build con ml-import puede sugerir una cuadrícula de beat basada en modelos durante la importación o el análisis. Para ello, deben estar configurados FFmpeg, el entorno de ejecución ONNX en DRDJ_ORT_LIBRARY y los modelos de beat en DRDJ_BEAT_MODELS. Si aparece Neural grid BPM proposal, verifica la sugerencia en el editor de cuadrícula del Deck y guarda la cuadrícula si los tiempos coinciden.
Marca las pistas en Preparar antes de abrir Herramientas → Mezclador de stems. Elige Solo preparados y después Preparar cola → Pistas marcadas → Verificar caché. Necesitas el original sin cambios y el paquete correspondiente. El instalador de escritorio no incluye modelos de IA. La importación y el análisis normal no generan stems.
Para crear stems se requiere una versión ML revisada, modelos autorizados, el entorno de ejecución y FFmpeg. Carga una pista en el deck A o B, elige ese deck y el modo automático y pulsa Preparar stems. Para varias pistas, usa la cola de preparación. La autorización de los modelos sigue pendiente.

## Encontrar la siguiente pista con el asistente local
Una vez configurado el asistente de biblioteca, en Preparar aparecerán las acciones Similar y Transition. Selecciona una pista analizada y elige Similar para una pista similar o Transition para una sugerencia de transición. Lee la justificación en la barra de estado y carga tu favorita para escucharla antes.
Para la configuración necesitas Python 3.11 o superior. Coloca library_assistant.py y library_similarity.py uno al lado del otro y, antes de iniciar, establece DRDJ_LIBRARY_ASSISTANT con la ruta absoluta a library_assistant.py. Sin un diccionario de características adicional, Similar compara el tempo. Indica un diccionario de incrustaciones preparado mediante DRDJ_EMBEDDING_DICTIONARY. El mismo asistente puede funcionar como un servicio MCP local, otorgando a un cliente conectado acceso de solo lectura para búsqueda de pistas, detalles de la pista y sugerencias.
