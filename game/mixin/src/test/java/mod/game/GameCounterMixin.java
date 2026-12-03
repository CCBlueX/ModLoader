package mod.game;

import com.llamalad7.mixinextras.injector.wrapoperation.Operation;
import com.llamalad7.mixinextras.injector.wrapoperation.WrapOperation;
import game.Counter;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.Redirect;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

/**
 * What a game's own mixins did to Counter before a mod is loaded into it.
 *
 * @agent claude-opus-5-5
 */
@Mixin(Counter.class)
public abstract class GameCounterMixin {
    @Shadow
    private String format(String label, int value) {
        throw new AssertionError();
    }

    @WrapOperation(method = "tripled", at = @At(value = "INVOKE", target = "Lgame/Counter;thrice(I)I"))
    private int thriceForTheGame(Counter counter, int value, Operation<Integer> original) {
        return original.call(counter, value) + 1000;
    }

    @Redirect(method = "doubled", at = @At(value = "INVOKE", target = "Lgame/Counter;twice(I)I"))
    private int twiceForTheGame(Counter counter, int value) {
        return value * 2 + 10;
    }

    @Inject(method = "describe", at = @At("HEAD"), cancellable = true)
    private void describeForTheGame(CallbackInfoReturnable<String> callback) {
        callback.setReturnValue(format("fast", 0));
    }
}
