package net.ccbluex.modloader;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import org.jspecify.annotations.Nullable;

/**
 * The steps of the request that runs, for whoever sent it to show: a line each in the file the request named, and
 * nothing when it named none. A step that cannot be written is lost, never the request.
 *
 * @agent claude-fable-5-2
 */
public final class Progress {

    private static volatile @Nullable Path file;

    private Progress() {
    }

    static void to(@Nullable String path) {
        file = path == null ? null : Path.of(path);
    }

    /** {@code step} is what a player reads, such as {@code Waiting for the game}. */
    public static void report(String step) {
        Path file = Progress.file;
        if (file == null) {
            return;
        }
        try {
            Files.writeString(file, step + "\n", StandardOpenOption.CREATE, StandardOpenOption.APPEND);
        } catch (IOException | RuntimeException _) {
        }
    }
}
