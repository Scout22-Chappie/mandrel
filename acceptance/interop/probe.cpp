// Read-only SDK consumer for values sw-asset does not expose. No import,
// animation, skinning, culling, or bounds calculations are implemented here.
#include <engine/resources/asset_contract.hpp>
#include <json-c/json.h>
#include <cstring>
#include <iostream>
#include <stdexcept>
#include <utility>

namespace {
using namespace omg::asset;
using Value = json_object*;

Value record(std::initializer_list<std::pair<const char*, Value>> fields) {
    auto out = json_object_new_object();
    for (auto [name, value] : fields) json_object_object_add(out, name, value);
    return out;
}

template<class Range, class Encode>
Value rows(const Range& values, Encode encode) {
    auto out = json_object_new_array();
    for (const auto& value : values) json_object_array_add(out, encode(value));
    return out;
}

Value number(std::size_t n) { return json_object_new_uint64(n); }
Value reference(unsigned i) { return i == none ? nullptr : number(i); }
Value real(double n) { return json_object_new_double(n); }
Value text(const std::string& s) { return json_object_new_string_len(s.data(), static_cast<int>(s.size())); }

template<class V>
Value vectorOf(const V& v) {
    auto out = json_object_new_array();
    for (int i = 0; i < v.length(); ++i) json_object_array_add(out, real(v[i]));
    return out;
}

Value matrix(const glm::mat4& m) {
    auto out = json_object_new_array();
    for (int i = 0; i < 16; ++i) json_object_array_add(out, real(m[i / 4][i % 4]));
    return out;
}

Value material(const MaterialAsset& m) {
    const unsigned slots[]{m.albedo.texture, m.metallicRoughness.texture, m.normal.texture,
                           m.occlusion.texture, m.emission.texture};
    return record({{"base_color", vectorOf(m.baseColor)}, {"emission", vectorOf(m.emissive)},
                   {"metallic", real(m.metallic)}, {"roughness", real(m.roughness)},
                   {"alpha_mode", text(m.alphaMode)}, {"double_sided", json_object_new_boolean(m.doubleSided)},
                   {"textures", rows(slots, reference)}});
}

Value mesh(const MeshAsset& m) {
    return rows(m.primitives, [](const Primitive& p) {
        return record({{"material", reference(p.material)}, {"vertices", number(p.geometry.vertices.size())},
                       {"triangles", number(p.geometry.indices.size() / 3)},
                       {"influence_sets", number(p.influences.size())}, {"targets", number(p.targets.size())}});
    });
}

Value skin(const Skin& s) {
    return record({{"skeleton", reference(s.skeleton)}, {"joints", rows(s.joints, number)},
                   {"inverse_bind", rows(s.inverseBindMatrices, matrix)}});
}

Value clipInfo(const omg::animation::Clip& clip) {
    auto channels = rows(clip.channels, [](const auto& ch) {
        using omg::animation::Path;
        const char* name;
        switch (ch.path) {
        case Path::rotation: name = "rotation"; break;
        case Path::translation: name = "translation"; break;
        case Path::scale: name = "scale"; break;
        case Path::weights: name = "weights"; break;
        default: throw std::runtime_error("unknown animation target");
        }
        return record({{"node", number(ch.node)}, {"path", json_object_new_string(name)},
                       {"times", rows(ch.times, real)}});
    });
    return record({{"duration", real(clip.duration)}, {"channels", channels}});
}

Value level(const PrefabAsset& asset, float distance) {
    const auto& scene = asset.scene;
    auto draws = rows(instantiatePrefab(asset, distance), [&](const Instance& instance) {
        auto points = rows(scene.meshes.at(instance.mesh).primitives, [&](const Primitive& p) {
            auto n = static_cast<unsigned>(p.geometry.vertices.size());
            const unsigned ids[]{0, n / 2, n - 1};
            return rows(ids, [&](unsigned i) { return vectorOf(worldVertex(scene, instance, p, i).position); });
        });
        return record({{"node", number(instance.node)}, {"mesh", number(instance.mesh)},
                       {"skin", reference(instance.skin)}, {"world", matrix(instance.world)},
                       {"minimum", vectorOf(instance.bounds.minimum)}, {"maximum", vectorOf(instance.bounds.maximum)},
                       {"world_vertices", points}});
    });
    return record({{"scene", number(asset.selectScene(distance))}, {"distance", real(distance)}, {"draws", draws}});
}

Value pose(const PrefabAsset& asset, unsigned clip = none, float seconds = 0) {
    auto levels = json_object_new_array();
    json_object_array_add(levels, level(asset, 0));
    for (const auto& lod : asset.lods) json_object_array_add(levels, level(asset, lod.distance));
    auto nodes = rows(asset.scene.nodes, [](const Node& n) {
        return record({{"world", matrix(n.world)}, {"weights", rows(n.weights, real)}});
    });
    auto attached = [&](const Attachment& a) {
        return record({{"node", reference(a.node)}, {"name", text(a.name)},
                       {"world", rows(asset.instances, [&](const auto& root) { return matrix(a.world(asset.scene, root)); })}});
    };
    return record({{"clip", reference(clip)}, {"seconds", clip == none ? nullptr : real(seconds)},
                   {"nodes", nodes}, {"levels", levels}, {"sockets", rows(asset.sockets, attached)},
                   {"colliders", rows(asset.colliders, attached)}});
}

Value measure(const char* filename) {
    auto asset = loadPrefab(filename);
    auto& scene = asset.scene;
    auto samples = json_object_new_array();
    json_object_array_add(samples, pose(asset));
    for (unsigned clip = 0; clip < scene.library.clips.size(); ++clip) {
        for (float t : {0.f, .0625f, .5f, 1.f, 2.f}) {
            evaluateScene(scene, clip, t);
            json_object_array_add(samples, pose(asset, clip, t));
        }
    }
    return record({{"roots", rows(asset.instances, matrix)}, {"meshes", rows(scene.meshes, mesh)},
                   {"materials", rows(scene.materials, material)}, {"skins", rows(scene.skins, skin)},
                   {"clips", rows(scene.library.clips, clipInfo)}, {"samples", samples}});
}
} // namespace

int main(int argc, char** argv) try {
    if (argc != 2) throw std::invalid_argument("sw-probe --identity | asset.swasset.json");
    if (std::strcmp(argv[1], "--identity") == 0) {
        std::cout << "{\"version\":\"" SDK_VERSION "\",\"revision\":\"" SDK_REVISION "\",\"capabilities\":"
                  << omg::asset::capabilitiesJson() << "}\n";
    } else {
        auto measurement = measure(argv[1]);
        std::cout << json_object_to_json_string_ext(measurement, JSON_C_TO_STRING_PLAIN) << '\n';
        json_object_put(measurement);
    }
    return std::cout ? 0 : 1;
} catch (const std::exception& error) {
    std::cerr << error.what() << '\n';
    return 1;
}
