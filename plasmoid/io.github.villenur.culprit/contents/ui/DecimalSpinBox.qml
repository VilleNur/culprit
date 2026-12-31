import QtQuick
import QtQuick.Controls as C

// Number field with one decimal. As in any SpinBox the numbers are whole, so 45 means 4.5.
C.SpinBox {
    editable: true
    // Not DoubleValidator: it reads "6.5" as 65 where the decimal mark is a comma.
    validator: RegularExpressionValidator { regularExpression: /\d{0,2}([.,]\d?)?/ }
    textFromValue: (val, locale) => (val / 10).toFixed(1)
    valueFromText: (txt, locale) => Math.round(Number(String(txt || "0").replace(",", ".")) * 10)
}
