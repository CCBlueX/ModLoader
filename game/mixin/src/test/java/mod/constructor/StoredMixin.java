package mod.constructor;

import game.Stored;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Redirect;

/** @agent qwen-4-max */
@Mixin(Stored.class)
public abstract class StoredMixin {
    @Redirect(method = "<init>", at = @At(value = "INVOKE", target = "Lgame/Stored;finish(I)I"))
    private static int timesTen(int value) {
        return value * 10;
    }
}