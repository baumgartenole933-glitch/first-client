package de.castcrafter.guard;

// ACHTUNG: GERÜST, NICHT GEGEN MINECRAFT 26.3 KOMPILIERT (siehe GuardMod.java).

import java.io.InputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.HexFormat;
import java.util.List;

import net.fabricmc.api.ClientModInitializer;
import net.fabricmc.loader.api.FabricLoader;
import net.fabricmc.loader.api.ModContainer;

/**
 * Client-Seite: baut die Liste "<modid> <sha256>" aller geladenen Mods
 * und sendet sie nach dem Join an den Server.
 */
public class GuardClient implements ClientModInitializer {

    @Override
    public void onInitializeClient() {
        // TODO (Fabric API 26.3): ClientPlayConnectionEvents.JOIN -> ClientPlayNetworking.send(payload(collect()))
    }

    static List<String> collect() {
        List<String> out = new ArrayList<>();
        for (ModContainer mod : FabricLoader.getInstance().getAllMods()) {
            // Eingebaute Mods (minecraft, java, fabricloader-intern) haben keine JAR-Datei
            for (Path root : mod.getOrigin().getPaths()) {
                if (Files.isRegularFile(root) && root.toString().endsWith(".jar")) {
                    out.add(mod.getMetadata().getId() + " " + sha256(root));
                }
            }
        }
        return out;
    }

    static String sha256(Path file) {
        try (InputStream in = Files.newInputStream(file)) {
            MessageDigest md = MessageDigest.getInstance("SHA-256");
            byte[] buf = new byte[65536];
            int n;
            while ((n = in.read(buf)) > 0) md.update(buf, 0, n);
            return HexFormat.of().formatHex(md.digest());
        } catch (Exception e) {
            return "error";
        }
    }
}
