// Extractor of the render pipelines: what the game expects of each pair of shaders (names, defines,
// resources, vertex layout, outputs, fixed state). Run on demand by rc-data (`shader_table.rs`), when
// a resource pack replaces shaders, never during the ordinary preparation. No window or GPU.
// Output, read by `shader_table.rs` (same order): little-endian, text = u32 length + UTF-8, constants
// of the game by name, list = u32 length + elements, optional = one byte then the value.
// Usage: java -cp <client jar;libraries> PipelineExtractor.java <output.bin>
import java.io.ByteArrayOutputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.*;
import java.util.function.BiConsumer;
import java.util.stream.Stream;
import com.mojang.blaze3d.pipeline.*;
import com.mojang.blaze3d.vertex.*;
import com.mojang.renderpearl.api.GpuFormat;
import com.mojang.renderpearl.api.pipeline.*;
import net.minecraft.SharedConstants;
import net.minecraft.client.CloudStatus;
import net.minecraft.client.renderer.RenderPassLayouts;
import net.minecraft.client.renderer.ShaderManager;
import net.minecraft.client.renderer.oit.OitStage;
import net.minecraft.client.renderer.pipeline.RenderPipelines;
import net.minecraft.client.renderer.pipeline.variant.DebugPrimitiveRenderPipelineVariant;
import net.minecraft.client.renderer.pipeline.variant.TerrainRenderPipelineVariant;
import net.minecraft.client.renderer.state.OptionsRenderState;

public class PipelineExtractor {
    /** The two terrains of the translucent family, with and without the image of the boats, share one name in the game. */
    static final String WATER_MASK = "CHECK_WATER_MASK";

    static ByteArrayOutputStream out = new ByteArrayOutputStream();

    static void u32(int v) {
        for (int i = 0; i < 4; i++) out.write(v >>> 8 * i);
    }

    static void f32(float v) {
        u32(Float.floatToIntBits(v));
    }

    static void flag(boolean v) {
        out.write(v ? 1 : 0);
    }

    static void text(Object o) {
        byte[] b = o.toString().getBytes(StandardCharsets.UTF_8);
        u32(b.length);
        out.writeBytes(b);
    }

    /** Component kind and count: packed formats keep their kind, which the reader refuses. */
    static void format(GpuFormat f) {
        text(f.componentType().name());
        out.write(f.componentCount());
    }

    static void blend(BlendEquation e) {
        text(e.sourceFactor().name());
        text(e.destFactor().name());
        text(e.op().name());
    }

    /** What does not depend on the player's options. The formats of the outputs and the images read are those of the pass. */
    static void pipeline(RenderPipeline p, RenderPassLayout.Subpass pass) {
        text(p.getShaders().get(ShaderType.VERTEX));
        text(p.getShaders().get(ShaderType.FRAGMENT));

        // In the order of the `#define` lines.
        Map<String, String> values = p.getShaderDefines().values();
        Set<String> flags = p.getShaderDefines().flags();
        u32(values.size() + flags.size());
        values.forEach((k, v) -> {
            text(k);
            flag(true);
            text(v);
        });
        for (String f : flags) {
            text(f);
            flag(false);
        }

        // The game keeps them in a set whose order changes from one launch to the next, and links by name.
        List<BindGroupLayout.UniformDescription> resources =
                new ArrayList<>(BindGroupLayout.flattenUniforms(p.getBindGroupLayouts()));
        resources.sort(Comparator.comparing(BindGroupLayout.UniformDescription::name));
        for (int i = resources.size() - 1; i > 0; i--)
            if (resources.get(i).equals(resources.get(i - 1))) resources.remove(i);
        u32(resources.size());
        for (BindGroupLayout.UniformDescription r : resources) {
            text(r.name());
            text(r.type().name());
            if (r.type() == UniformType.TEXEL_BUFFER) format(r.gpuFormat());
        }

        // Images of the pass read at the place of the fragment, by index.
        u32(pass.inputAttachments().size());
        for (byte attachment : pass.inputAttachments()) flag(attachment != RenderPassLayout.ATTACHMENT_UNUSED);

        List<VertexFormat> buffers = p.getVertexFormatBindings();
        u32((int) buffers.stream().filter(Objects::nonNull).count());
        for (int slot = 0; slot < buffers.size(); slot++) {
            VertexFormat b = buffers.get(slot);
            if (b == null) continue;
            u32(slot);
            u32(b.getVertexSize());
            u32(b.getStepRate());
            u32(b.getElements().size());
            for (VertexFormatElement e : b.getElements()) {
                text(e.name());
                u32(e.offset());
                format(e.format());
            }
        }

        u32(p.getColorTargetStates().size());
        for (int i = 0; i < p.getColorTargetStates().size(); i++) {
            ColorTargetState t = p.getColorTargetStates().get(i);
            flag(t != null);
            if (t == null) continue;
            format(pass.renderPassLayout().attachmentFormats().get(pass.colorAttachments().getByte(i)));
            flag(t.blendFunction().isPresent());
            t.blendFunction().ifPresent(b -> {
                blend(b.color());
                blend(b.alpha());
            });
            out.write(t.writeMask());
        }

        DepthStencilState d = p.getDepthStencilState();
        flag(d != null);
        if (d != null) {
            if (d.stencilTest() != null) throw new IllegalStateException(p.getLocation() + ": stencil test");
            text(d.depthTest().name());
            flag(d.writeDepth());
            f32(d.depthBiasScaleFactor());
            f32(d.depthBiasConstant());
        }
        flag(p.isCull());
        flag(switch (p.getPolygonMode()) {
            case FILL -> false;
            case WIREFRAME -> true;
        });
        text(p.getPrimitiveTopology().name());
        u32(p.pushConstantSize());
    }

    /** Every terrain: the reload only prepares some of them, the others are built when the world first asks for them. */
    static void terrain(BiConsumer<RenderPipeline, RenderPassLayout.Subpass> add) {
        boolean[] both = {false, true};
        for (var variant : TerrainRenderPipelineVariant.values())
            for (boolean fog : both)
                for (boolean clouds : both)
                    for (boolean multidraw : both)
                        for (boolean mask : both) {
                            if (mask && !variant.supportsOit()) continue;
                            for (boolean wireframe : both)
                                add.accept(RenderPipelines.terrain(new RenderPipelines.TerrainParameters(
                                        variant, fog, clouds, multidraw, wireframe, null, mask)),
                                        RenderPassLayouts.COLOR_DEPTH.subpass(0));
                            if (!variant.supportsOit()) continue;
                            for (OitStage stage : OitStage.values())
                                add.accept(RenderPipelines.terrain(new RenderPipelines.TerrainParameters(
                                        variant, fog, clouds, multidraw, false, stage, mask)), stage.subpass());
                        }
    }

    /** Faces and points of the debug displays: no reload prepares them. */
    static void debug(BiConsumer<RenderPipeline, RenderPassLayout.Subpass> add) {
        for (var variant : List.of(DebugPrimitiveRenderPipelineVariant.POINTS, DebugPrimitiveRenderPipelineVariant.QUADS,
                DebugPrimitiveRenderPipelineVariant.TRIANGLE_FAN)) {
            add.accept(RenderPipelines.debugPrimitive(new RenderPipelines.DebugPrimitiveParameters(variant, null)),
                    RenderPassLayouts.COLOR_DEPTH.subpass(0));
            for (OitStage stage : OitStage.values())
                add.accept(RenderPipelines.debugPrimitive(
                        new RenderPipelines.DebugPrimitiveParameters(variant, stage)), stage.subpass());
        }
    }

    public static void main(String[] args) throws Exception {
        // No game bootstrap: the pipelines do not need it (same output) and the player waits for this program.
        SharedConstants.tryDetectVersion();
        text(SharedConstants.getCurrentVersion().name());
        TreeMap<String, byte[]> all = new TreeMap<>();
        Map<String, Integer> required = new HashMap<>();
        // Reloads that need the pipeline, one bit each: improved transparency 1, improved fog 2, draws gathered
        // in one command 4, and 8 times the clouds (none, fast, fancy).
        for (int reload = 0; reload < 24; reload++) {
            int bit = 1 << reload;
            OptionsRenderState options = new OptionsRenderState();
            options.improvedTransparency = (reload & 1) != 0;
            options.improvedFog = (reload & 2) != 0;
            options.cloudStatus = new CloudStatus[] {CloudStatus.OFF, CloudStatus.FAST, CloudStatus.FANCY}[reload >> 3];
            var context = new ShaderManager.PipelineCompilationContext(options, (reload & 4) != 0);
            Stream.concat(RenderPipelines.staticPipelinesToPrecompile(), RenderPipelines.dynamicPipelinesToPrecompile(context))
                    .forEach(key -> required.merge(add(all, key.pipeline(), key.subpass()), bit, (a, b) -> a | b));
        }
        terrain((pipeline, pass) -> add(all, pipeline, pass));
        debug((pipeline, pass) -> add(all, pipeline, pass));
        ByteArrayOutputStream table = out;
        u32(all.size());
        all.forEach((name, body) -> {
            text(name);
            u32(required.getOrDefault(name, 0));
            table.writeBytes(body);
        });
        Files.write(Path.of(args[0]), table.toByteArray());
        System.exit(0);
    }

    /** Adds the pipeline under a name of its own, which it returns; two of the same name have to be the same. */
    static String add(Map<String, byte[]> all, RenderPipeline p, RenderPassLayout.Subpass pass) {
        String name = p.getLocation() + (p.getShaderDefines().flags().contains(WATER_MASK) ? "_check_water_mask" : "");
        ByteArrayOutputStream table = out;
        out = new ByteArrayOutputStream();
        pipeline(p, pass);
        byte[] body = out.toByteArray();
        out = table;
        byte[] before = all.putIfAbsent(name, body);
        if (before != null && !Arrays.equals(before, body)) throw new IllegalStateException("two pipelines named " + name);
        return name;
    }
}
