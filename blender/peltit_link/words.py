# SPDX-License-Identifier: Apache-2.0
"""The texts in Russian; the English ones are in the code."""

_RU = {
    "Connect to PeltIt": "Подключиться к PeltIt",
    "Looks for PeltIt on this computer and comes back when the link is lost": "Ищет PeltIt на этом компьютере и восстанавливает связь после обрыва",
    "Send to PeltIt": "Отправить в PeltIt",
    "Sends the selected objects with their modifiers": "Отправляет выделенные объекты с их модификаторами",
    "Stop updating": "Не обновлять",
    "PeltIt keeps the model but gets no more changes of it": "Модель останется в PeltIt, но её изменения больше не отправляются",
    "Send the material": "Отправить материал",
    "Bakes the active material into maps and adds it to the library of PeltIt": "Запекает активный материал в карты и добавляет его в библиотеку PeltIt",
    "Off": "Выключено",
    "Looking for PeltIt…": "Поиск PeltIt…",
    "PeltIt and the add-on have different versions": "Версии PeltIt и дополнения не совпадают",
    "Connected": "Подключено",
    "Turn on the link with Blender in PeltIt": "Включите связь с Blender в PeltIt",
    "Connect": "Подключиться",
    "Disconnect": "Отключиться",
    "Send the selected objects as": "Отправить выделенное как",
    "Decals": "Декали",
    "Update while editing": "Обновлять при правке",
    "Sends the model again each time you pause after a change": "Отправляет модель снова после каждой паузы в правке",
    "Map size": "Размер карт",
    "Sent": "Отправлено",
    "Sending…": "Отправка…",
    "PeltIt is busy, try again": "PeltIt занят, попробуйте ещё раз",
    "Another project is open in PeltIt: send the model again": "В PeltIt открыт другой проект: отправьте модель ещё раз",
    "PeltIt could not read it": "PeltIt не смог это прочитать",
    "PeltIt could not write the file": "PeltIt не смог записать файл",
    "PeltIt could not take it": "PeltIt не смог это принять",
    "The link was lost": "Связь прервалась",
    "Nothing to send: no faces": "Нечего отправить: нет граней",
    "The model is too large or could not be exported": "Модель слишком большая или не экспортируется",
    "Leave the edit mode: the model has bones or shape keys": "Выйдите из режима правки: у модели есть кости или ключи формы",
    "The material needs a Principled BSDF at its output": "На выходе материала нужен Principled BSDF",
}

WORDS = {
    code: {(context, key): text for key, text in _RU.items() for context in ("*", "Operator")}
    for code in ("ru_RU", "ru")
}
