package de.castcrafter.guard;

// ACHTUNG: GERÜST, NICHT GEGEN MINECRAFT 26.3 KOMPILIERT.
// Die Klassen- und Methodennamen der Netzwerk-API (CustomPacketPayload, StreamCodec,
// Identifier/ResourceLocation, ServerPlayNetworking) ändern sich zwischen Versionen.
// Passe sie beim ersten Build an die Fabric-API-Doku für 26.3 an: https://docs.fabricmc.net/

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

import net.fabricmc.api.ModInitializer;
import net.fabricmc.loader.api.FabricLoader;

/**
 * Server-Seite: Beim Join sendet der Client eine Liste (Mod-ID + SHA-256 der JAR).
 * Der Server vergleicht sie mit config/castcrafter-guard-whitelist.txt und
 * trennt Spieler, deren Liste nicht erlaubt ist oder die keine Liste senden.
 *
 * Whitelist-Format: eine Zeile pro erlaubter Mod: "<modid> <sha256>"
 * Mods, die nur clientseitig harmlos sind (z. B. Sodium), kommen ebenfalls in die Liste.
 * Alles, was nicht in der Liste steht (z. B. Xray, Killaura), führt zum Kick.
 */
public class GuardMod implements ModInitializer {
    public static final String MOD_ID = "castcrafter_guard";

    private static Set<String> whitelist = new HashSet<>();

    @Override
    public void onInitialize() {
        loadWhitelist();
        // TODO (Fabric API 26.3):
        // 1. Payload-Typ "castcrafter_guard:modlist" registrieren (Codec: Liste aus "id hash"-Strings).
        // 2. ServerPlayConnectionEvents.JOIN: Timer starten (z. B. 10 s). Kommt bis dahin
        //    keine Liste an, wird der Spieler mit Hinweis "Castcrafter Guard fehlt" getrennt.
        // 3. ServerPlayNetworking.registerGlobalReceiver: validate(list) aufrufen,
        //    bei Fehler disconnect mit den abweichenden Einträgen als Text.
    }

    static void loadWhitelist() {
        Path file = FabricLoader.getInstance().getConfigDir().resolve("castcrafter-guard-whitelist.txt");
        try {
            if (!Files.exists(file)) {
                Files.writeString(file, "# <modid> <sha256 der JAR-Datei>\n");
            }
            Set<String> set = new HashSet<>();
            for (String line : Files.readAllLines(file)) {
                line = line.trim();
                if (!line.isEmpty() && !line.startsWith("#")) set.add(line.toLowerCase());
            }
            whitelist = set;
        } catch (IOException e) {
            throw new RuntimeException("Whitelist konnte nicht gelesen werden", e);
        }
    }

    /** @return leere Liste, wenn alles erlaubt ist, sonst die nicht erlaubten Einträge. */
    public static List<String> validate(List<String> clientEntries) {
        return clientEntries.stream()
                .map(String::toLowerCase)
                .filter(e -> !whitelist.contains(e))
                .toList();
    }
}
