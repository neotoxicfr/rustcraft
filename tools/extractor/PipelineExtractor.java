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
import com.mojang.renderpearl.api.GpuFormat;
import com.mojang.renderpearl.api.pipeline.*;
import com.mojang.renderpearl.api.vertex.*;
import net.minecraft.SharedConstants;
import net.minecraft.client.renderer.RenderPipelines;

public class PipelineExtractor {
    static final ByteArrayOutputStream out = new ByteArrayOutputStream();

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

    static void pipeline(RenderPipeline p, boolean required) {
        text(p.getLocation());
        flag(required);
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
        u32(resources.size());
        for (BindGroupLayout.UniformDescription r : resources) {
            text(r.name());
            text(r.type().name());
            if (r.type() == UniformType.TEXEL_BUFFER) format(r.gpuFormat());
        }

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
        for (ColorTargetState t : p.getColorTargetStates()) {
            flag(t != null);
            if (t == null) continue;
            format(t.format());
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

    public static void main(String[] args) throws Exception {
        // No game bootstrap: the pipelines do not need it (same output) and the player waits for this program.
        SharedConstants.tryDetectVersion();
        text(SharedConstants.getCurrentVersion().name());
        TreeMap<String, RenderPipeline> all = new TreeMap<>();
        Set<String> required = new HashSet<>();
        for (RenderPipeline p : RenderPipelines.requiredPipelines()) {
            all.put(p.getLocation().toString(), p);
            required.add(p.getLocation().toString());
        }
        for (RenderPipeline p : RenderPipelines.optionalPipelines()) all.putIfAbsent(p.getLocation().toString(), p);
        u32(all.size());
        all.forEach((name, p) -> pipeline(p, required.contains(name)));
        Files.write(Path.of(args[0]), out.toByteArray());
        System.exit(0);
    }
}
