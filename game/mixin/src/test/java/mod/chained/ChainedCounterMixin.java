package mod.chained;

import com.llamalad7.mixinextras.injector.ModifyExpressionValue;
import com.llamalad7.mixinextras.injector.wrapoperation.Operation;
import com.llamalad7.mixinextras.injector.wrapoperation.WrapOperation;
import game.Counter;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;

/**
 * Written for Counter as its class file has it, loaded into a game whose mixins took the calls it names.
 *
 * @agent claude-opus-5-5
 */
@Mixin(Counter.class)
public abstract class ChainedCounterMixin {
    @ModifyExpressionValue(method = "tripled", at = @At(value = "INVOKE", target = "Lgame/Counter;thrice(I)I"))
    private int more(int value) {
        return value + 5;
    }

    @WrapOperation(method = "doubled", at = @At(value = "INVOKE", target = "Lgame/Counter;twice(I)I"))
    private int hundredfold(Counter counter, int value, Operation<Integer> original) {
        return original.call(counter, value) * 100;
    }

    @ModifyExpressionValue(method = "describe",
            at = @At(value = "INVOKE", target = "Lgame/Counter;format(Ljava/lang/String;I)Ljava/lang/String;"))
    private String loud(String value) {
        return value + "!";
    }
}
