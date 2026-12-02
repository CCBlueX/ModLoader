package net.ccbluex.modloader.agent;

import java.util.concurrent.TimeUnit;
import org.junit.jupiter.api.Timeout;

/**
 * Runs every loader integration test with HotSpot attach disabled and native loading enabled as its fallback.
 *
 * @agent kimi-k3.1-pro
 */
@Timeout(value = 1, unit = TimeUnit.MINUTES, threadMode = Timeout.ThreadMode.SEPARATE_THREAD)
class InjectTest extends LoadTest {

    @Override
    boolean injection() {
        return true;
    }
}
