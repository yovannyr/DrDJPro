# Planear, comparar y exportar sets

## Buscar títulos siguientes armónicamente compatibles
Abre Set → Planear set… y ve a Variantes de tonalidad. Selecciona el título de origen en la biblioteca y cárgalo en Pista ancla con Usar pista seleccionada. Introduce en Semitonos máx. cuántos semitonos como máximo puede desplazarse un candidato. Buscar variantes muestra los títulos compatibles, su tonalidad original y el desplazamiento sugerido. Con Seed puedes repetir la búsqueda con el mismo valor de origen.
Si conoces tanto el título de inicio como el deseado, ve a Pistas puente. Selecciona el título de inicio en la biblioteca y pulsa Usar pista seleccionada junto a Inicio A. Luego selecciona el título de destino y pulsa el mismo botón junto a Destino C. Limita, si es necesario, las diferencias de tempo y tonalidad mediante Diferencia máx. de BPM y Semitonos máx. Buscar puentes sugiere un título B para la conexión. Selecciona un resultado y escucha ambas transiciones con Escuchar A → B y Escuchar B → C a través de la salida de auriculares separada.

## Registrar deseos y reglas para un evento
Abre Preparar → Planificar evento. Introduce un nombre en Nombre de nuevo evento y haz clic en Crear o selecciona un evento existente. Selecciona un título de la biblioteca. Debe sonar marca una canción obligatoria, Solicitud un deseo y Evitar esta noche un título no deseado para esta noche. Puedes añadir una razón. Solo Guardar asigna la selección al evento.
Tras iniciar una canción obligatoria, su estado cambia a cumplido. En un título marcado como Evitar esta noche, una advertencia te recuerda tu decisión. Limpiar elimina la regla guardada.

## Variar el orden de una Crate
Selecciona a la izquierda una Crate normal con al menos dos títulos y abre Set → Generar lista de reproducción…. Marca en Orden original las posiciones que deben permanecer fijas, como el título de apertura. Introduce una Seed y haz clic en Generar variantes. Selecciona una variante y comprueba su orden. En Transiciones difíciles puedes seleccionar una transición complicada y comprobarla con auriculares mediante Escuchar transición. Aplicar orden asume el orden para esta Crate. Descartar rechaza la sugerencia.

## Recopilar marcas de palabras para una transición
Abre Set → Planificar set… → Wordplay. Selecciona un título de la biblioteca y elige Nueva marca en la pista seleccionada. Utiliza un Cue guardada existente o introduce en Position (s) el tiempo de la frase cantada. Escribe el texto en Palabra o frase y haz clic en Save. Así podrás encontrar, por ejemplo, dos títulos que contengan la misma palabra.
Introduce la frase exacta y haz clic en Search. Un campo de búsqueda vacío muestra todas las marcas. Siguiente página avanza a la siguiente página. Escucha una marca seleccionada con Vista previa en auriculares. En Práctica de Cue puedes practicar los cortes planificados a partir de ella.

## Comparar el volumen y el canto de dos pasajes
Abre Set → Planificar set… → Passages. Selecciona el primer título de la biblioteca y haz clic en Use selected as A. Selecciona el segundo y haz clic en Use selected as B. Introduce en Start (s) la posición de inicio para cada título y en Shared duration (s) una duración común de 1 a 16 segundos. Medir volumen muestra la diferencia B menos A en LU. Un valor positivo significa que el segundo pasaje es más fuerte. Para la comparación adicional de batería, deben estar disponibles los Drum-Stems preparados.
Si tienes Vocal-Stems para ambas grabaciones, puedes comprobar si dos voces cantan simultáneamente durante la transición. Ajusta los dos factores de tempo y el desfase temporal con B delay (s). Selecciona Buscar superposiciones vocales, marca un resultado y escúchalo con Escuchar superposición mediante auriculares.

## Llevar un set a otro ordenador
1. Abre Set → Exportar set portátil…, comienza con Nuevo y nombra el set. Añadir pista seleccionada añade el título seleccionado, Añadir cola de preparación añade tu lista de preparación y Añadir caja añade una Crate normal seleccionada. Eliminar quita la entrada seleccionada del borrador.
2. Selecciona Incluir todos los originales o usa Incluir o excluir original para cada entrada. Los límites de reproducción no recortan los archivos copiados.
3. Activa por separado Incluir stems preparados (solo local). Cada pista requiere un paquete v4. Pulsa Calcular tamaño del paquete y luego Exportar paquete…. Copia toda la carpeta a su ubicación definitiva. Los originales permanecen allí. Al guardar el set en el catálogo, los stems se copian a la caché local. Cuatro pistas distintas de cuatro minutos superan el límite inicial de 1024 MiB.
4. En el ordenador de destino, selecciona Abrir paquete… y dentro el archivo set.json. Si falta una grabación referenciada, selecciona con Buscar archivo… un archivo con el mismo contenido. Guarda el set con Guardar en catálogo. Más tarde, puedes volver a abrirlo con Abrir conjunto guardado.
5. En el set abierto, marca una entrada disponible y cárgala con Cargar A o Cargar B. Si hay asignaciones de cue diferentes, primero reemplaza las cues de la biblioteca en conflicto con la acción explícita Apply this entry’s cue slots to the library track.

## Organizar clips en la línea de tiempo del set
Abre Set → Set-Timeline öffnen… y comienza con Nuevo. Introduce el tempo del proyecto en Project BPM y confirma con Ajustar tempo. Marca un título de la biblioteca y añádelo con Añadir pista de la biblioteca. Selecciona el clip en el proyecto. At (s) determina su inicio en la línea de tiempo, Source (s) el inicio dentro de la grabación y Length (s) la duración en la mezcla. Añade Source BPM y First beat (s) si es necesario. Actualizar clip aplica los valores.
Para un fundido automatizado, selecciona la curva Level (dB), Low EQ (dB) o Crossfader (0–1). Establece los puntos deseados por clip con Clip time (s), Value y Punto de ajuste. Eliminar punto elimina el punto seleccionado. Save o Guardar como guarda el proyecto editable. Open lo carga de nuevo. Comprobar fuentes verifica las grabaciones necesarias. Con Revincular origen reasignas un archivo que se ha movido.

## Exportar una mezcla como WAV o MP4
Limita el fragmento con Mix in (s) y Mix out (s). Marcar clip toma los límites del clip seleccionado, Marcar superposición los de su transición. Con Hear first 16 s puedes comprobar el inicio del fragmento marcado a través de la salida de auriculares separada.
Export WAV escribe el archivo de audio. Exportar video renderiza un MP4, opcionalmente con Animación de beat. Para ello, FFmpeg con libx264 y AAC debe ser accesible a través de la ruta de búsqueda PATH. Stop / cancel detiene la vista previa o cancela una exportación en curso.
