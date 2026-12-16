package mod.constructor;

import game.Constructed;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Redirect;

/**
 * @agent deepseek-v4.1-flash-free
 */
@Mixin(Constructed.class)
public abstract class ConstructorMixin {
    @Redirect(method = "<init>", at = @At(value = "INVOKE", target = "Lgame/Constructed;compute(I)I"))
    private static int doubleCompute(int value) {
        return value * 2;
    }
}
