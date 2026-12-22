# kotlinx.serialization models in the Jellyfin SDK and in Lira are looked up reflectively by their companions.
-keepclassmembers @kotlinx.serialization.Serializable class ** {
    *** Companion;
    kotlinx.serialization.KSerializer serializer(...);
}
-dontwarn org.slf4j.**
