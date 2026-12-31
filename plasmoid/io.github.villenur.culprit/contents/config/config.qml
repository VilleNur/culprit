import QtQuick
import org.kde.plasma.configuration

ConfigModel {
    ConfigCategory {
        name: "Panel"
        icon: "configure-shortcuts"
        source: "configPanel.qml"
    }
    ConfigCategory {
        name: "Pop-up & Hover"
        icon: "view-list-details"
        source: "configPopup.qml"
    }
    ConfigCategory {
        name: "Monitoring & Spikes"
        icon: "speedometer"
        source: "configMonitor.qml"
    }
    ConfigCategory {
        name: "History & Trends"
        icon: "view-history"
        source: "configHistory.qml"
    }
    ConfigCategory {
        name: "Apps & Rules"
        icon: "view-filter"
        source: "configRules.qml"
    }
}
