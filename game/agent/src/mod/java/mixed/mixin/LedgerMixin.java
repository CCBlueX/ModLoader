package mixed.mixin;

import com.llamalad7.mixinextras.injector.wrapoperation.Operation;
import com.llamalad7.mixinextras.injector.wrapoperation.WrapOperation;
import net.minecraft.world.Ledger;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;

/**
 * Changes what a static initializer that ran before the mod loaded made, as Fabric API does to the payload codecs.
 *
 * @agent claude-opus-5-5
 */
@Mixin(Ledger.class)
abstract class LedgerMixin {

    @WrapOperation(method = "<clinit>", at = @At(value = "INVOKE",
            target = "Lnet/minecraft/world/Ledger;open(Ljava/lang/String;)Ljava/lang/StringBuilder;"))
    private static StringBuilder sign(String name, Operation<StringBuilder> original) {
        return original.call(name).append(" signed by ").append(name);
    }
}
