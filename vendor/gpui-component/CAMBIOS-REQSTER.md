# Cambios de Reqster sobre gpui-component 0.13.0

Copia sin tocar de gpui-component 0.13.0 (licencia Apache 2.0, ver
LICENSE-APACHE), salvo estos dos cambios para que el cursor del mouse sea
la mano en todo lo que se puede presionar:

- `src/button/button.rs`: todo botón habilitado muestra la mano (antes solo
  los de tipo enlace o texto). Cubre la X que cierra los diálogos, la X de
  los avisos y la X que vacía un campo.
- `src/menu/menu_item.rs`: los ítems habilitados de los menús muestran la
  mano.

Para actualizar la librería: copiar la versión nueva encima y volver a
aplicar estos dos cambios.
